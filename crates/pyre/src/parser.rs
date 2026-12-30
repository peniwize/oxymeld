//! Port of `re/_parser.py`: pattern text to syntax tree, with all of Python's
//! validation, in the same order and with the same messages.

use crate::unicode;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::ops::{BitOr, BitOrAssign};

/// Flags for compiling a pattern, with the values of Python's `re.RegexFlag`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Flags(pub(crate) u32);

impl Flags {
    pub const NONE: Flags = Flags(0);
    pub const IGNORECASE: Flags = Flags(2);
    pub const LOCALE: Flags = Flags(4);
    pub const MULTILINE: Flags = Flags(8);
    pub const DOTALL: Flags = Flags(16);
    pub const UNICODE: Flags = Flags(32);
    pub const VERBOSE: Flags = Flags(64);
    pub const ASCII: Flags = Flags(256);

    const TYPE: Flags = Flags(4 | 32 | 256);

    /// The value of the equivalent Python flags.
    pub fn bits(self) -> u32 {
        self.0
    }

    /// Flags from the value of Python flags; `None` if there is an unknown
    /// (or unsupported: DEBUG) bit.
    pub fn from_bits(bits: u32) -> Option<Flags> {
        (bits & !0b1_0111_1110 == 0).then_some(Flags(bits))
    }

    pub fn contains(self, other: Flags) -> bool {
        self.0 & other.0 == other.0
    }

    fn intersects(self, other: Flags) -> bool {
        self.0 & other.0 != 0
    }

    /// `_compiler._combine_flags()`
    pub(crate) fn combine(self, add: Flags, del: Flags) -> Flags {
        let mut flags = self.0;
        if add.intersects(Flags::TYPE) {
            flags &= !Flags::TYPE.0;
        }
        Flags((flags | add.0) & !del.0)
    }

    /// `_parser.FLAGS`
    fn from_token(token: &Token) -> Option<Flags> {
        if token.escaped.is_some() {
            return None;
        }
        Some(match token.first {
            'i' => Flags::IGNORECASE,
            'L' => Flags::LOCALE,
            'm' => Flags::MULTILINE,
            's' => Flags::DOTALL,
            'x' => Flags::VERBOSE,
            'a' => Flags::ASCII,
            'u' => Flags::UNICODE,
            _ => return None,
        })
    }
}

impl BitOr for Flags {
    type Output = Flags;
    fn bitor(self, other: Flags) -> Flags {
        Flags(self.0 | other.0)
    }
}

impl BitOrAssign for Flags {
    fn bitor_assign(&mut self, other: Flags) {
        self.0 |= other.0;
    }
}

/// Which Python exception corresponds to an [`Error`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    /// `re.error` (`re.PatternError`)
    Pattern,
    /// `OverflowError`, for a repetition number that is too large
    Overflow,
    /// `ValueError`, for incompatible flags or a number with too many digits
    Value,
    /// `RecursionError`, for a pattern nested too deeply
    Recursion,
}

/// The reason why a pattern was rejected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub kind: ErrorKind,
    /// Python's message, without the position.
    pub message: String,
    /// Index in the pattern (characters for str, bytes for bytes patterns).
    pub position: Option<usize>,
}

impl Error {
    pub(crate) fn other(kind: ErrorKind, message: &str) -> Error {
        Error {
            kind,
            message: message.into(),
            position: None,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)?;
        match self.position {
            Some(position) => write!(f, " at position {position}"),
            None => Ok(()),
        }
    }
}

impl std::error::Error for Error {}

type Result<T> = std::result::Result<T, Error>;

pub const MAXREPEAT: u32 = u32::MAX;
const MAXWIDTH: u128 = 1 << 64;

/// The interpreter's recursion limit is 1000 frames, of which a nested group
/// takes two in the parser (`_parse_sub` and `_parse`).  This is what is left
/// for the parser when `re.compile()` is called from a module's top level.
const MAX_FRAMES: u32 = 992;

/// `sys.int_info.default_max_str_digits`
const MAX_INT_DIGITS: usize = 4300;

/// Values are those of `_constants.ATCODES`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum At {
    Beginning = 0,
    BeginningString = 2,
    Boundary = 3,
    NonBoundary = 4,
    End = 5,
    EndString = 7,
}

/// Values are those of `_constants.CHCODES`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    Digit = 0,
    NotDigit = 1,
    Space = 2,
    NotSpace = 3,
    Word = 4,
    NotWord = 5,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SetItem {
    Negate,
    Literal(u32),
    Range(u32, u32),
    Category(Category),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepeatKind {
    Max,
    Min,
    Possessive,
}

#[derive(Debug)]
pub enum Node {
    Literal(u32),
    NotLiteral(u32),
    Any,
    In(Vec<SetItem>),
    At(At),
    Branch(Vec<Seq>),
    Group {
        group: Option<u32>,
        add: Flags,
        del: Flags,
        body: Seq,
    },
    Atomic(Seq),
    Repeat {
        kind: RepeatKind,
        min: u32,
        max: u32,
        body: Seq,
    },
    GroupRef(u32),
    GroupRefExists {
        group: u32,
        yes: Seq,
        no: Option<Seq>,
    },
    Assert {
        behind: bool,
        negate: bool,
        body: Seq,
    },
    Failure,
}

impl Node {
    /// Python's `==` on parsed items.  Items containing a SubPattern are
    /// compared by identity there, so two of them are never equal.
    fn same(&self, other: &Node) -> bool {
        match (self, other) {
            (Node::Literal(a), Node::Literal(b)) => a == b,
            (Node::NotLiteral(a), Node::NotLiteral(b)) => a == b,
            (Node::Any, Node::Any) | (Node::Failure, Node::Failure) => true,
            (Node::In(a), Node::In(b)) => a == b,
            (Node::At(a), Node::At(b)) => a == b,
            (Node::GroupRef(a), Node::GroupRef(b)) => a == b,
            _ => false,
        }
    }
}

/// A sequence of items (Python's `SubPattern`).
#[derive(Debug, Default)]
pub struct Seq {
    pub items: Vec<Node>,
    width: Cell<Option<(u128, u128)>>,
}

impl Seq {
    /// Minimum and maximum number of characters that can be matched.
    pub fn width(&self, group_widths: &[Option<(u128, u128)>]) -> (u128, u128) {
        if let Some(width) = self.width.get() {
            return width;
        }
        let (mut lo, mut hi) = (0u128, 0u128);
        for item in &self.items {
            let (l, h) = match item {
                Node::Branch(items) => items.iter().fold((MAXWIDTH, 0), |(i, j), item| {
                    let (l, h) = item.width(group_widths);
                    (i.min(l), j.max(h))
                }),
                Node::Atomic(body) | Node::Group { body, .. } => body.width(group_widths),
                Node::Repeat { min, max, body, .. } => {
                    let (i, j) = body.width(group_widths);
                    let h = if *max == MAXREPEAT && j != 0 {
                        // The total is limited to this below.
                        MAXWIDTH
                    } else {
                        j * *max as u128
                    };
                    (i * *min as u128, h)
                }
                Node::Any | Node::In(_) | Node::Literal(_) | Node::NotLiteral(_) => (1, 1),
                Node::GroupRef(group) => group_widths[*group as usize].unwrap_or((0, 0)),
                Node::GroupRefExists { yes, no, .. } => {
                    let (i, j) = yes.width(group_widths);
                    match no {
                        Some(no) => {
                            let (l, h) = no.width(group_widths);
                            (i.min(l), j.max(h))
                        }
                        None => (0, j),
                    }
                }
                Node::At(_) | Node::Assert { .. } | Node::Failure => (0, 0),
            };
            lo = lo.saturating_add(l);
            hi = hi.saturating_add(h);
        }
        let width = (lo.min(MAXWIDTH), hi.min(MAXWIDTH));
        self.width.set(Some(width));
        width
    }
}

/// One character of the pattern, or a backslash and the character after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Token {
    first: char,
    escaped: Option<char>,
}

impl Token {
    fn is(&self, c: char) -> bool {
        self.first == c && self.escaped.is_none()
    }

    fn is_one_of(&self, chars: &str) -> bool {
        self.escaped.is_none() && chars.contains(self.first)
    }

    fn len(&self) -> usize {
        1 + self.escaped.is_some() as usize
    }

    fn is_alpha(&self) -> bool {
        self.escaped.is_none() && unicode::is_alpha(self.first as u32)
    }

    fn append_to(&self, text: &mut String) {
        text.push(self.first);
        text.extend(self.escaped);
    }
}

impl fmt::Display for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.first)?;
        self.escaped.map_or(Ok(()), |c| write!(f, "{c}"))
    }
}

struct Tokenizer {
    is_text: bool,
    /// Bytes patterns are decoded as Latin-1.
    chars: Vec<char>,
    index: usize,
    next: Option<Token>,
}

impl Tokenizer {
    fn new(chars: Vec<char>, is_text: bool) -> Result<Tokenizer> {
        let mut source = Tokenizer {
            is_text,
            chars,
            index: 0,
            next: None,
        };
        source.advance()?;
        Ok(source)
    }

    fn advance(&mut self) -> Result<()> {
        let mut index = self.index;
        let Some(&first) = self.chars.get(index) else {
            self.next = None;
            return Ok(());
        };
        let mut escaped = None;
        if first == '\\' {
            index += 1;
            escaped = self.chars.get(index).copied();
            if escaped.is_none() {
                return Err(Error {
                    kind: ErrorKind::Pattern,
                    message: "bad escape (end of pattern)".into(),
                    position: Some(self.chars.len() - 1),
                });
            }
        }
        self.index = index + 1;
        self.next = Some(Token { first, escaped });
        Ok(())
    }

    fn next_is(&self, c: char) -> bool {
        self.next.is_some_and(|t| t.is(c))
    }

    fn next_one_of(&self, chars: &str) -> bool {
        self.next.is_some_and(|t| t.is_one_of(chars))
    }

    fn eat(&mut self, c: char) -> Result<bool> {
        let found = self.next_is(c);
        if found {
            self.advance()?;
        }
        Ok(found)
    }

    fn get(&mut self) -> Result<Option<Token>> {
        let this = self.next;
        self.advance()?;
        Ok(this)
    }

    /// Moves up to `n` characters of the set `chars` to `result`.
    fn get_while(&mut self, n: usize, chars: &str, result: &mut String) -> Result<()> {
        for _ in 0..n {
            match self.next {
                Some(token) if token.is_one_of(chars) => result.push(token.first),
                _ => break,
            }
            self.advance()?;
        }
        Ok(())
    }

    fn get_until(&mut self, terminator: char, name: &str) -> Result<String> {
        let mut result = String::new();
        loop {
            match self.get()? {
                None if result.is_empty() => return Err(self.error(format!("missing {name}"), 0)),
                None => {
                    return Err(self.error(
                        format!("missing {terminator}, unterminated name"),
                        count(&result),
                    ))
                }
                Some(c) if c.is(terminator) => {
                    if result.is_empty() {
                        return Err(self.error(format!("missing {name}"), 1));
                    }
                    return Ok(result);
                }
                Some(c) => c.append_to(&mut result),
            }
        }
    }

    fn tell(&self) -> usize {
        self.index - self.next.map_or(0, |t| t.len())
    }

    fn seek(&mut self, index: usize) -> Result<()> {
        self.index = index;
        self.advance()
    }

    fn error(&self, message: impl Into<String>, offset: usize) -> Error {
        let mut message = message.into();
        if !self.is_text && !message.is_ascii() {
            // bytes patterns only contain characters below U+0100
            message = message
                .chars()
                .map(|c| {
                    if c.is_ascii() {
                        c.to_string()
                    } else {
                        format!("\\x{:02x}", c as u32)
                    }
                })
                .collect();
        }
        Error {
            kind: ErrorKind::Pattern,
            message,
            position: Some(self.tell().saturating_sub(offset)),
        }
    }

    fn check_group_name(&self, name: &str, offset: usize) -> Result<()> {
        if (self.is_text || name.is_ascii()) && unicode::is_identifier(name) {
            return Ok(());
        }
        Err(self.error(
            format!("bad character in group name {}", unicode::repr_str(name)),
            count(name) + offset,
        ))
    }
}

/// Python's `len()`
fn count(text: &str) -> usize {
    text.chars().count()
}

/// `int()` of a string of ASCII digits; `None` if it does not fit.
fn parse_int(digits: &str) -> Result<Option<u32>> {
    if digits.len() > MAX_INT_DIGITS {
        return Err(Error::other(
            ErrorKind::Value,
            &format!(
                "Exceeds the limit ({MAX_INT_DIGITS} digits) for integer string conversion: \
                 value has {} digits; use sys.set_int_max_str_digits() to increase the limit",
                digits.len()
            ),
        ));
    }
    Ok(digits.parse().ok())
}

const DIGITS: &str = "0123456789";
const OCT_DIGITS: &str = "01234567";
const HEX_DIGITS: &str = "0123456789abcdefABCDEF";
const WHITESPACE: &str = " \t\n\r\x0b\x0c";

/// An escape sequence that stands for a character or a class.
enum Escape {
    Literal(u32),
    Category(Category),
    At(At),
    GroupRef(u32),
}

/// `_parser.ESCAPES` (without `\b`, which depends on the context)
fn simple_escape(c: char) -> Option<Escape> {
    Some(match c {
        'a' => Escape::Literal(7),
        'f' => Escape::Literal(12),
        'n' => Escape::Literal(10),
        'r' => Escape::Literal(13),
        't' => Escape::Literal(9),
        'v' => Escape::Literal(11),
        '\\' => Escape::Literal(92),
        'd' => Escape::Category(Category::Digit),
        'D' => Escape::Category(Category::NotDigit),
        's' => Escape::Category(Category::Space),
        'S' => Escape::Category(Category::NotSpace),
        'w' => Escape::Category(Category::Word),
        'W' => Escape::Category(Category::NotWord),
        _ => return None,
    })
}

/// Result of parsing a syntax tree.
pub struct Parsed {
    pub seq: Seq,
    pub flags: Flags,
    /// Entry 0 is unused.
    pub group_widths: Vec<Option<(u128, u128)>>,
}

struct Parser {
    source: Tokenizer,
    flags: Flags,
    group_names: HashMap<String, u32>,
    group_widths: Vec<Option<(u128, u128)>>,
    lookbehind_groups: Option<usize>,
    /// Numbers used in `(?(n)...)` and the position of their first use.
    group_ref_positions: Vec<(u32, usize)>,
    frames: u32,
}

pub fn parse(chars: Vec<char>, is_text: bool, flags: Flags) -> Result<Parsed> {
    let mut parser = Parser {
        source: Tokenizer::new(chars, is_text)?,
        flags,
        group_names: HashMap::new(),
        group_widths: vec![None],
        lookbehind_groups: None,
        group_ref_positions: Vec::new(),
        frames: 0,
    };
    let seq = parser.parse_sub(flags.contains(Flags::VERBOSE), false)?;
    let flags = fix_flags(is_text, parser.flags)?;

    if parser.source.next.is_some() {
        return Err(parser.source.error("unbalanced parenthesis", 0));
    }
    for (group, position) in &parser.group_ref_positions {
        if *group as usize >= parser.group_widths.len() {
            return Err(Error {
                kind: ErrorKind::Pattern,
                message: format!("invalid group reference {group}"),
                position: Some(*position),
            });
        }
    }
    Ok(Parsed {
        seq,
        flags,
        group_widths: parser.group_widths,
    })
}

fn fix_flags(is_text: bool, flags: Flags) -> Result<Flags> {
    let error = |message| Err(Error::other(ErrorKind::Value, message));
    if is_text {
        if flags.contains(Flags::LOCALE) {
            return error("cannot use LOCALE flag with a str pattern");
        }
        if !flags.contains(Flags::ASCII) {
            return Ok(flags | Flags::UNICODE);
        }
        if flags.contains(Flags::UNICODE) {
            return error("ASCII and UNICODE flags are incompatible");
        }
    } else {
        if flags.contains(Flags::UNICODE) {
            return error("cannot use UNICODE flag with a bytes pattern");
        }
        if flags.contains(Flags::LOCALE | Flags::ASCII) {
            return error("ASCII and LOCALE flags are incompatible");
        }
    }
    Ok(flags)
}

impl Parser {
    fn enter(&mut self) -> Result<()> {
        self.frames += 1;
        if self.frames > MAX_FRAMES {
            return Err(Error::other(
                ErrorKind::Recursion,
                "maximum recursion depth exceeded",
            ));
        }
        Ok(())
    }

    /// Fails unless the group is complete, i.e. can be referred to.
    fn check_group(&self, group: u32) -> bool {
        matches!(self.group_widths.get(group as usize), Some(Some(_)))
    }

    fn check_lookbehind_group(&self, group: u32) -> Result<()> {
        if let Some(first) = self.lookbehind_groups {
            if !self.check_group(group) {
                return Err(self.source.error("cannot refer to an open group", 0));
            }
            if group as usize >= first {
                return Err(self.source.error(
                    "cannot refer to group defined in the same lookbehind subpattern",
                    0,
                ));
            }
        }
        Ok(())
    }

    /// Hexadecimal and named escapes, which are the same everywhere.
    /// `Ok(None)` if `c` does not start one of them.
    fn char_escape(&mut self, c: char, escape: &mut String) -> Result<Option<u32>> {
        let is_text = self.source.is_text;
        let digits = match c {
            'x' => 2,
            'u' if is_text => 4,
            'U' if is_text => 8,
            'N' if is_text => {
                if !self.source.eat('{')? {
                    return Err(self.source.error("missing {", 0));
                }
                let name = self.source.get_until('}', "character name")?;
                return match unicode::lookup_name(&name) {
                    Some(cp) => Ok(Some(cp)),
                    None => Err(self.source.error(
                        format!("undefined character name {}", unicode::repr_str(&name)),
                        count(&name) + r"\N{}".len(),
                    )),
                };
            }
            _ => return Ok(None),
        };
        self.source.get_while(digits, HEX_DIGITS, escape)?;
        if escape.len() != 2 + digits {
            return Err(self
                .source
                .error(format!("incomplete escape {escape}"), escape.len()));
        }
        match u32::from_str_radix(&escape[2..], 16) {
            Ok(cp) if cp <= 0x10ffff => Ok(Some(cp)),
            _ => Err(self.bad_escape(escape)),
        }
    }

    fn bad_escape(&self, escape: &str) -> Error {
        self.source
            .error(format!("bad escape {escape}"), count(escape))
    }

    fn octal(&self, escape: &str) -> Result<u32> {
        let value = u32::from_str_radix(&escape[1..], 8).unwrap_or(u32::MAX);
        if value > 0o377 {
            return Err(self.source.error(
                format!("octal escape value {escape} outside of range 0-0o377"),
                escape.len(),
            ));
        }
        Ok(value)
    }

    /// An escape inside a character set.
    fn class_escape(&mut self, c: char) -> Result<SetItem> {
        match simple_escape(c) {
            Some(Escape::Literal(cp)) => return Ok(SetItem::Literal(cp)),
            Some(Escape::Category(category)) => return Ok(SetItem::Category(category)),
            _ => {}
        }
        if c == 'b' {
            return Ok(SetItem::Literal(8));
        }
        let mut escape = format!("\\{c}");
        if let Some(cp) = self.char_escape(c, &mut escape)? {
            return Ok(SetItem::Literal(cp));
        }
        if OCT_DIGITS.contains(c) {
            self.source.get_while(2, OCT_DIGITS, &mut escape)?;
            return self.octal(&escape).map(SetItem::Literal);
        }
        if c.is_ascii_alphanumeric() {
            return Err(self.bad_escape(&escape));
        }
        Ok(SetItem::Literal(c as u32))
    }

    /// An escape outside of character sets.
    fn escape(&mut self, c: char) -> Result<Escape> {
        if let Some(escape) = simple_escape(c) {
            return Ok(escape);
        }
        match c {
            'A' => return Ok(Escape::At(At::BeginningString)),
            'b' => return Ok(Escape::At(At::Boundary)),
            'B' => return Ok(Escape::At(At::NonBoundary)),
            'z' | 'Z' => return Ok(Escape::At(At::EndString)),
            _ => {}
        }
        let mut escape = format!("\\{c}");
        if let Some(cp) = self.char_escape(c, &mut escape)? {
            return Ok(Escape::Literal(cp));
        }
        if c == '0' {
            self.source.get_while(2, OCT_DIGITS, &mut escape)?;
            return self.octal(&escape).map(Escape::Literal);
        }
        if c.is_ascii_digit() {
            // an octal escape or a decimal group reference
            if self.source.next_one_of(DIGITS) {
                self.source.get_while(1, DIGITS, &mut escape)?;
                if escape[1..].bytes().all(|b| b < b'8') && self.source.next_one_of(OCT_DIGITS) {
                    self.source.get_while(1, OCT_DIGITS, &mut escape)?;
                    return self.octal(&escape).map(Escape::Literal);
                }
            }
            let group: u32 = escape[1..].parse().unwrap_or(u32::MAX);
            if (group as usize) < self.group_widths.len() {
                if !self.check_group(group) {
                    return Err(self
                        .source
                        .error("cannot refer to an open group", escape.len()));
                }
                self.check_lookbehind_group(group)?;
                return Ok(Escape::GroupRef(group));
            }
            return Err(self
                .source
                .error(format!("invalid group reference {group}"), escape.len() - 1));
        }
        if c.is_ascii_alphabetic() {
            return Err(self.bad_escape(&escape));
        }
        Ok(Escape::Literal(c as u32))
    }

    /// An alternation: `a|b|c`
    fn parse_sub(&mut self, mut verbose: bool, nested: bool) -> Result<Seq> {
        self.enter()?;
        let mut items: Vec<Seq> = Vec::new();
        loop {
            let first = !nested && items.is_empty();
            items.push(self.parse_items(verbose, first)?);
            if !self.source.eat('|')? {
                break;
            }
            if !nested {
                verbose = self.flags.contains(Flags::VERBOSE);
            }
        }
        self.frames -= 1;

        if items.len() == 1 {
            return Ok(items.remove(0));
        }

        // Move a prefix that all alternatives share out of the branch.
        let prefix_len = {
            let (head, tail) = items.split_first().expect("not empty");
            head.items
                .iter()
                .enumerate()
                .take_while(|(i, node)| {
                    tail.iter()
                        .all(|item| item.items.get(*i).is_some_and(|other| other.same(node)))
                })
                .count()
        };
        let mut seq = Seq::default();
        for (i, item) in items.iter_mut().enumerate() {
            let prefix = item.items.drain(..prefix_len);
            if i == 0 {
                seq.items.extend(prefix);
            }
        }

        // Use a character set if every alternative is a single character.
        let mut set = Vec::new();
        let is_set = items.iter().all(|item| match &item.items[..] {
            [Node::Literal(c)] => {
                set.push(SetItem::Literal(*c));
                true
            }
            [Node::In(other)] if other[0] != SetItem::Negate => {
                set.extend_from_slice(other);
                true
            }
            _ => false,
        });
        seq.items.push(if is_set {
            Node::In(unique(set))
        } else {
            Node::Branch(items)
        });
        Ok(seq)
    }

    /// A sequence without `|` (`_parse()` in Python).
    fn parse_items(&mut self, mut verbose: bool, first: bool) -> Result<Seq> {
        self.enter()?;
        let mut items: Vec<Node> = Vec::new();
        while let Some(this) = self.source.next {
            if this.is_one_of("|)") {
                break;
            }
            self.source.advance()?;

            if verbose {
                if this.is_one_of(WHITESPACE) {
                    continue;
                }
                if this.is('#') {
                    // An escaped newline does not end the comment.
                    while self.source.get()?.is_some_and(|t| !t.is('\n')) {}
                    continue;
                }
            }

            if let Some(c) = this.escaped {
                items.push(match self.escape(c)? {
                    Escape::Literal(cp) => Node::Literal(cp),
                    Escape::Category(category) => Node::In(vec![SetItem::Category(category)]),
                    Escape::At(at) => Node::At(at),
                    Escape::GroupRef(group) => Node::GroupRef(group),
                });
                continue;
            }
            match this.first {
                '[' => items.push(self.parse_set()?),
                '*' | '+' | '?' | '{' => self.parse_repeat(this.first, &mut items)?,
                '.' => items.push(Node::Any),
                '(' => self.parse_group(&mut verbose, first, &mut items)?,
                '^' => items.push(Node::At(At::Beginning)),
                '$' => items.push(Node::At(At::End)),
                c => items.push(Node::Literal(c as u32)),
            }
        }
        self.frames -= 1;

        // unpack non-capturing groups
        let mut seq = Seq::default();
        for item in items {
            match item {
                Node::Group {
                    group: None,
                    add: Flags::NONE,
                    del: Flags::NONE,
                    body,
                } => seq.items.extend(body.items),
                item => seq.items.push(item),
            }
        }
        Ok(seq)
    }

    /// A character set, after its `[`.
    fn parse_set(&mut self) -> Result<Node> {
        let here = self.source.tell() - 1;
        let unterminated =
            |source: &Tokenizer| source.error("unterminated character set", source.tell() - here);
        let mut set = Vec::new();
        let negate = self.source.eat('^')?;
        loop {
            let Some(this) = self.source.get()? else {
                return Err(unterminated(&self.source));
            };
            if this.is(']') && !set.is_empty() {
                break;
            }
            let lo = self.set_member(this)?;
            if !self.source.eat('-')? {
                set.push(lo);
                continue;
            }
            // potential range
            let Some(that) = self.source.get()? else {
                return Err(unterminated(&self.source));
            };
            if that.is(']') {
                set.push(lo);
                set.push(SetItem::Literal('-' as u32));
                break;
            }
            let hi = self.set_member(that)?;
            match (lo, hi) {
                (SetItem::Literal(lo), SetItem::Literal(hi)) if lo <= hi => {
                    set.push(SetItem::Range(lo, hi))
                }
                _ => {
                    return Err(self.source.error(
                        format!("bad character range {this}-{that}"),
                        this.len() + 1 + that.len(),
                    ))
                }
            }
        }
        let mut set = unique(set);
        Ok(match set[..] {
            [SetItem::Literal(c)] if negate => Node::NotLiteral(c),
            [SetItem::Literal(c)] => Node::Literal(c),
            _ => {
                if negate {
                    set.insert(0, SetItem::Negate);
                }
                Node::In(set)
            }
        })
    }

    fn set_member(&mut self, token: Token) -> Result<SetItem> {
        match token.escaped {
            Some(c) => self.class_escape(c),
            None => Ok(SetItem::Literal(token.first as u32)),
        }
    }

    /// A quantifier, after its first character.
    fn parse_repeat(&mut self, this: char, items: &mut Vec<Node>) -> Result<()> {
        let here = self.source.tell();
        let (min, max) = match this {
            '?' => (0, 1),
            '*' => (0, MAXREPEAT),
            '+' => (1, MAXREPEAT),
            _ => {
                if self.source.next_is('}') {
                    items.push(Node::Literal(this as u32));
                    return Ok(());
                }
                let (mut lo, mut hi) = (String::new(), String::new());
                self.source.get_while(usize::MAX, DIGITS, &mut lo)?;
                if self.source.eat(',')? {
                    self.source.get_while(usize::MAX, DIGITS, &mut hi)?;
                } else {
                    hi.clone_from(&lo);
                }
                if !self.source.eat('}')? {
                    items.push(Node::Literal(this as u32));
                    return self.source.seek(here);
                }
                let number = |digits: &str, default| match digits {
                    "" => Ok(default),
                    _ => match parse_int(digits)? {
                        Some(n) if n < MAXREPEAT => Ok(n),
                        _ => Err(Error::other(
                            ErrorKind::Overflow,
                            "the repetition number is too large",
                        )),
                    },
                };
                let min = number(&lo, 0)?;
                let max = number(&hi, MAXREPEAT)?;
                if max < min {
                    return Err(self.source.error(
                        "min repeat greater than max repeat",
                        self.source.tell() - here,
                    ));
                }
                (min, max)
            }
        };
        let offset = self.source.tell() - here + 1;
        let body = match items.pop() {
            None | Some(Node::At(_)) => return Err(self.source.error("nothing to repeat", offset)),
            Some(Node::Repeat { .. }) => return Err(self.source.error("multiple repeat", offset)),
            Some(Node::Group {
                group: None,
                add: Flags::NONE,
                del: Flags::NONE,
                body,
            }) => body,
            Some(item) => Seq {
                items: vec![item],
                ..Seq::default()
            },
        };
        let kind = if self.source.eat('?')? {
            RepeatKind::Min
        } else if self.source.eat('+')? {
            RepeatKind::Possessive
        } else {
            RepeatKind::Max
        };
        items.push(Node::Repeat {
            kind,
            min,
            max,
            body,
        });
        Ok(())
    }

    fn unexpected_end(&self) -> Error {
        self.source.error("unexpected end of pattern", 0)
    }

    fn end_group(&mut self, start: usize) -> Result<()> {
        if self.source.eat(')')? {
            return Ok(());
        }
        Err(self.source.error(
            "missing ), unterminated subpattern",
            self.source.tell() - start,
        ))
    }

    /// Anything that starts with a parenthesis, after that.
    fn parse_group(
        &mut self,
        verbose: &mut bool,
        first: bool,
        items: &mut Vec<Node>,
    ) -> Result<()> {
        let start = self.source.tell() - 1;
        let mut capture = true;
        let mut atomic = false;
        let mut name = None;
        let (mut add, mut del) = (Flags::NONE, Flags::NONE);

        if self.source.eat('?')? {
            let Some(token) = self.source.get()? else {
                return Err(self.unexpected_end());
            };
            // An escaped character is not a valid extension.
            match token.escaped.map_or(token.first, |_| '\\') {
                'P' => {
                    if self.source.eat('<')? {
                        let text = self.source.get_until('>', "group name")?;
                        self.source.check_group_name(&text, 1)?;
                        name = Some(text);
                    } else if self.source.eat('=')? {
                        items.push(self.parse_named_reference()?);
                        return Ok(());
                    } else {
                        let Some(token) = self.source.get()? else {
                            return Err(self.unexpected_end());
                        };
                        return Err(self
                            .source
                            .error(format!("unknown extension ?P{token}"), token.len() + 2));
                    }
                }
                ':' => capture = false,
                '#' => loop {
                    if self.source.next.is_none() {
                        return Err(self.source.error(
                            "missing ), unterminated comment",
                            self.source.tell() - start,
                        ));
                    }
                    if self.source.get()?.is_some_and(|t| t.is(')')) {
                        return Ok(());
                    }
                },
                c @ ('=' | '!' | '<') => {
                    items.push(self.parse_assertion(c, *verbose, start)?);
                    return Ok(());
                }
                '(' => {
                    items.push(self.parse_conditional(*verbose, start)?);
                    return Ok(());
                }
                '>' => {
                    capture = false;
                    atomic = true;
                }
                _ if token.is('-') || Flags::from_token(&token).is_some() => {
                    match self.parse_flags(token)? {
                        None => {
                            // global flags
                            if !first || !items.is_empty() {
                                return Err(self.source.error(
                                    "global flags not at the start of the expression",
                                    self.source.tell() - start,
                                ));
                            }
                            *verbose = self.flags.contains(Flags::VERBOSE);
                            return Ok(());
                        }
                        Some(flags) => (add, del) = flags,
                    }
                    capture = false;
                }
                _ => {
                    return Err(self
                        .source
                        .error(format!("unknown extension ?{token}"), token.len() + 1))
                }
            }
        }

        let group = if capture {
            Some(self.open_group(name)?)
        } else {
            None
        };
        let verbose = (*verbose || add.contains(Flags::VERBOSE)) && !del.contains(Flags::VERBOSE);
        let body = self.parse_sub(verbose, true)?;
        self.end_group(start)?;
        if let Some(group) = group {
            let width = body.width(&self.group_widths);
            self.group_widths[group as usize] = Some(width);
        }
        items.push(if atomic {
            Node::Atomic(body)
        } else {
            Node::Group {
                group,
                add,
                del,
                body,
            }
        });
        Ok(())
    }

    fn open_group(&mut self, name: Option<String>) -> Result<u32> {
        let group = self.group_widths.len() as u32;
        self.group_widths.push(None);
        if let Some(name) = name {
            if let Some(old) = self.group_names.get(&name) {
                return Err(self.source.error(
                    format!(
                        "redefinition of group name {} as group {group}; was group {old}",
                        unicode::repr_str(&name)
                    ),
                    count(&name) + 1,
                ));
            }
            self.group_names.insert(name, group);
        }
        Ok(group)
    }

    fn group_by_name(&self, name: &str) -> Result<u32> {
        self.source.check_group_name(name, 1)?;
        self.group_names.get(name).copied().ok_or_else(|| {
            self.source.error(
                format!("unknown group name {}", unicode::repr_str(name)),
                count(name) + 1,
            )
        })
    }

    /// `(?P=name)`, after the equals sign.
    fn parse_named_reference(&mut self) -> Result<Node> {
        let name = self.source.get_until(')', "group name")?;
        let group = self.group_by_name(&name)?;
        if !self.check_group(group) {
            return Err(self
                .source
                .error("cannot refer to an open group", count(&name) + 1));
        }
        self.check_lookbehind_group(group)?;
        Ok(Node::GroupRef(group))
    }

    /// `(?=...)`, `(?!...)`, `(?<=...)` or `(?<!...)`, after the character `c`.
    fn parse_assertion(&mut self, mut c: char, verbose: bool, start: usize) -> Result<Node> {
        let behind = c == '<';
        let outer_groups = self.lookbehind_groups;
        if behind {
            let Some(token) = self.source.get()? else {
                return Err(self.unexpected_end());
            };
            if !token.is_one_of("=!") {
                return Err(self
                    .source
                    .error(format!("unknown extension ?<{token}"), token.len() + 2));
            }
            c = token.first;
            if outer_groups.is_none() {
                self.lookbehind_groups = Some(self.group_widths.len());
            }
        }
        let body = self.parse_sub(verbose, true)?;
        self.lookbehind_groups = outer_groups;
        self.end_group(start)?;
        let negate = c == '!';
        if negate && body.items.is_empty() {
            return Ok(Node::Failure);
        }
        Ok(Node::Assert {
            behind,
            negate,
            body,
        })
    }

    /// `(?(group)yes|no)`, after the second parenthesis.
    fn parse_conditional(&mut self, verbose: bool, start: usize) -> Result<Node> {
        let name = self.source.get_until(')', "group name")?;
        let group = if name.bytes().all(|b| b.is_ascii_digit()) {
            let group = parse_int(&name)?;
            if group == Some(0) {
                return Err(self.source.error("bad group number", name.len() + 1));
            }
            // MAXGROUPS
            let Some(group) = group.filter(|&g| g < i32::MAX as u32 / 2) else {
                let digits = name.trim_start_matches('0');
                return Err(self
                    .source
                    .error(format!("invalid group reference {digits}"), name.len() + 1));
            };
            if !self.group_ref_positions.iter().any(|(g, _)| *g == group) {
                self.group_ref_positions
                    .push((group, self.source.tell() - name.len() - 1));
            }
            group
        } else {
            self.group_by_name(&name)?
        };
        self.check_lookbehind_group(group)?;
        let yes = self.parse_items(verbose, false)?;
        let no = if self.source.eat('|')? {
            let no = self.parse_items(verbose, false)?;
            if self.source.next_is('|') {
                return Err(self
                    .source
                    .error("conditional backref with more than two branches", 0));
            }
            Some(no)
        } else {
            None
        };
        self.end_group(start)?;
        Ok(Node::GroupRefExists { group, yes, no })
    }

    /// Inline flags; `None` for global ones, which are added to `self.flags`.
    fn parse_flags(&mut self, first: Token) -> Result<Option<(Flags, Flags)>> {
        let (mut add, mut del) = (Flags::NONE, Flags::NONE);
        let mut token = first;
        let is_text = self.source.is_text;
        // The flag of the token, or an error about what is missing.
        let flag_of = |source: &Tokenizer, token: &Token, missing: &str| {
            Flags::from_token(token).ok_or_else(|| {
                let message = if token.is_alpha() {
                    "unknown flag"
                } else {
                    missing
                };
                source.error(message, token.len())
            })
        };

        if !token.is('-') {
            loop {
                let flag = flag_of(&self.source, &token, "missing -, : or )")?;
                if is_text && flag == Flags::LOCALE {
                    return Err(self.source.error(
                        "bad inline flags: cannot use 'L' flag with a str pattern",
                        0,
                    ));
                }
                if !is_text && flag == Flags::UNICODE {
                    return Err(self.source.error(
                        "bad inline flags: cannot use 'u' flag with a bytes pattern",
                        0,
                    ));
                }
                add |= flag;
                if flag.intersects(Flags::TYPE) && Flags(add.0 & Flags::TYPE.0) != flag {
                    return Err(self.source.error(
                        "bad inline flags: flags 'a', 'u' and 'L' are incompatible",
                        0,
                    ));
                }
                token = self
                    .source
                    .get()?
                    .ok_or_else(|| self.source.error("missing -, : or )", 0))?;
                if token.is_one_of(")-:") {
                    break;
                }
            }
        }
        if token.is(')') {
            self.flags |= add;
            return Ok(None);
        }
        if token.is('-') {
            token = self
                .source
                .get()?
                .ok_or_else(|| self.source.error("missing flag", 0))?;
            let mut flag = flag_of(&self.source, &token, "missing flag")?;
            loop {
                if flag.intersects(Flags::TYPE) {
                    return Err(self.source.error(
                        "bad inline flags: cannot turn off flags 'a', 'u' and 'L'",
                        0,
                    ));
                }
                del |= flag;
                token = self
                    .source
                    .get()?
                    .ok_or_else(|| self.source.error("missing :", 0))?;
                if token.is(':') {
                    break;
                }
                flag = flag_of(&self.source, &token, "missing :")?;
            }
        }
        if add.intersects(del) {
            return Err(self
                .source
                .error("bad inline flags: flag turned on and off", 1));
        }
        Ok(Some((add, del)))
    }
}

/// Removes duplicates, keeping the first of each.
fn unique(mut items: Vec<SetItem>) -> Vec<SetItem> {
    let mut seen = HashSet::new();
    items.retain(|item| seen.insert(*item));
    items
}
