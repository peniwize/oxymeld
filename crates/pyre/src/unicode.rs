// SPDX-FileCopyrightText: 2001 Python Software Foundation
// SPDX-FileCopyrightText: 1991-2025 Unicode, Inc.
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later AND Python-2.0.1 AND Unicode-3.0
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// the Unicode data of Python.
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

//! Character properties and names as the reference Python defines them.

use crate::tables::unidata as data;
use std::sync::OnceLock;

fn record(cp: u32) -> (u8, i32, i32) {
    if cp > 0x10ffff {
        return (0, 0, 0);
    }
    let block = data::STAGE1[(cp >> data::SHIFT) as usize] as usize;
    let index = (block << data::SHIFT) + (cp as usize & ((1 << data::SHIFT) - 1));
    data::RECORDS[data::STAGE2[index] as usize]
}

fn has(cp: u32, flag: u8) -> bool {
    record(cp).0 & flag != 0
}

/// `str.isspace()`
pub fn is_space(cp: u32) -> bool {
    has(cp, data::SPACE)
}

/// `str.isdecimal()`
pub fn is_decimal(cp: u32) -> bool {
    has(cp, data::DECIMAL)
}

/// `\w` for str patterns: `str.isalnum()` or an underscore.
pub fn is_word(cp: u32) -> bool {
    cp == '_' as u32 || has(cp, data::ALNUM)
}

pub fn is_alpha(cp: u32) -> bool {
    has(cp, data::ALPHA)
}

pub fn is_printable(cp: u32) -> bool {
    has(cp, data::PRINTABLE)
}

/// `str.isidentifier()`
pub fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| has(c as u32, data::ID_START))
        && chars.all(|c| has(c as u32, data::ID_CONTINUE))
}

/// `_sre.unicode_tolower()`
pub fn to_lower(cp: u32) -> u32 {
    cp.wrapping_add_signed(record(cp).1)
}

pub fn to_upper(cp: u32) -> u32 {
    cp.wrapping_add_signed(record(cp).2)
}

/// `_sre.unicode_iscased()`
pub fn is_cased(cp: u32) -> bool {
    let (_, lower, upper) = record(cp);
    lower != 0 || upper != 0
}

/// `re._casefix._EXTRA_CASES.get(cp)`
pub fn extra_cases(cp: u32) -> Option<&'static [u32]> {
    data::EXTRA_CASES.binary_search_by_key(&cp, |e| e.0).ok().map(|i| data::EXTRA_CASES[i].1)
}

const LEAD: &str = "G,GG,N,D,DD,R,M,B,BB,S,SS,,J,JJ,C,K,T,P,H";
const VOWEL: &str = "A,AE,YA,YAE,EO,E,YEO,YE,O,WA,WAE,OE,YO,U,WEO,WE,WI,YU,EU,YI,I";
const TRAIL: &str = ",G,GG,GS,N,NJ,NH,D,L,LG,LM,LB,LS,LT,LP,LH,M,B,BS,S,SS,NG,J,C,K,T,P,H";

/// Removes the longest syllable of `table` that `rest` starts with and
/// returns its index.
fn take_syllable(rest: &mut &str, table: &str) -> Option<u32> {
    let (index, found) = table
        .split(',')
        .enumerate()
        .filter(|(_, s)| rest.starts_with(s))
        // On equal length the first one wins, but no two are equal.
        .max_by_key(|(_, s)| s.len())?;
    *rest = &rest[found.len()..];
    Some(index as u32)
}

fn in_ranges(cp: u32, ranges: &[(u32, u32)]) -> bool {
    ranges.iter().any(|&(lo, hi)| (lo..=hi).contains(&cp))
}

/// The character named by `\N{name}`: `unicodedata.lookup(name)`, except that
/// named sequences are not found (`re` rejects them).
pub fn lookup_name(name: &str) -> Option<u32> {
    static NAMES: OnceLock<Vec<u8>> = OnceLock::new();

    if !name.is_ascii() {
        return None;
    }
    let name = name.to_ascii_uppercase();

    if let Some(mut rest) = name.strip_prefix("HANGUL SYLLABLE ") {
        let lead = take_syllable(&mut rest, LEAD)?;
        let vowel = take_syllable(&mut rest, VOWEL)?;
        let trail = take_syllable(&mut rest, TRAIL)?;
        return rest.is_empty().then_some(0xac00 + (lead * 21 + vowel) * 28 + trail);
    }
    for (prefix, ranges) in
        [("CJK UNIFIED IDEOGRAPH-", &data::CJK[..]), ("TANGUT IDEOGRAPH-", &data::TANGUT[..])]
    {
        if let Some(hex) = name.strip_prefix(prefix) {
            let valid = (4..=6).contains(&hex.len())
                && !hex.starts_with('0')
                && hex.bytes().all(|b| b.is_ascii_hexdigit());
            let cp = valid.then(|| u32::from_str_radix(hex, 16).ok()).flatten()?;
            return in_ranges(cp, ranges).then_some(cp);
        }
    }

    let names = NAMES.get_or_init(|| {
        miniz_oxide::inflate::decompress_to_vec_zlib(include_bytes!("tables/names.bin"))
            .expect("the embedded name list is valid")
    });
    // Lines are "NAME\tHEX\n".
    let line = memchr::memmem::find_iter(names, name.as_bytes()).find(|&at| {
        (at == 0 || names[at - 1] == b'\n') && names.get(at + name.len()) == Some(&b'\t')
    })?;
    let hex = names[line + name.len() + 1..].split(|&b| b == b'\n').next()?;
    u32::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()
}

/// `repr()` of a str.
pub fn repr_str(s: &str) -> String {
    repr(s.chars().map(|c| c as u32), false)
}

/// `repr()` of a bytes object.
pub fn repr_bytes(s: &[u8]) -> String {
    format!("b{}", repr(s.iter().map(|&b| b as u32), true))
}

fn repr(chars: impl Iterator<Item = u32> + Clone, bytes: bool) -> String {
    use std::fmt::Write;

    let has = |q: char| chars.clone().any(|c| c == q as u32);
    let quote = if has('\'') && !has('"') { '"' } else { '\'' };
    let mut out = String::from(quote);
    for cp in chars {
        let c = char::from_u32(cp).unwrap_or('\u{fffd}');
        let _ = match c {
            '\\' => write!(out, "\\\\"),
            '\n' => write!(out, "\\n"),
            '\r' => write!(out, "\\r"),
            '\t' => write!(out, "\\t"),
            _ if c == quote => write!(out, "\\{c}"),
            ' '..='~' => write!(out, "{c}"),
            _ if bytes || cp < 0x80 => write!(out, "\\x{cp:02x}"),
            _ if is_printable(cp) => write!(out, "{c}"),
            _ if cp < 0x100 => write!(out, "\\x{cp:02x}"),
            _ if cp < 0x10000 => write!(out, "\\u{cp:04x}"),
            _ => write!(out, "\\U{cp:08x}"),
        };
    }
    out.push(quote);
    out
}
