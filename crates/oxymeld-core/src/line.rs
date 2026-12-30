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

//! Compact stand-ins for lines of text.
//!
//! The diff code only ever asks whether two lines are equal and whether a line is empty, so
//! there is no need to keep a copy of every line: a 128-bit keyed hash answers both questions
//! in 16 bytes per line whatever the length of the line.

use siphasher::sip128::{Hasher128, SipHasher13};
use std::hash::Hasher;
use std::sync::OnceLock;

/// Something the matchers can compare.
pub trait Line: Clone + Eq + std::hash::Hash {
    /// Whether this is an empty line (Python: `not line`).
    fn is_blank(&self) -> bool;
}

impl Line for char {
    fn is_blank(&self) -> bool {
        false
    }
}

impl Line for String {
    fn is_blank(&self) -> bool {
        self.is_empty()
    }
}

impl Line for &str {
    fn is_blank(&self) -> bool {
        self.is_empty()
    }
}

/// The hash of one line's text.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct LineKey(u128);

impl LineKey {
    /// The key of an empty line.
    pub const EMPTY: LineKey = LineKey(0);

    pub fn new(text: &str) -> Self {
        if text.is_empty() {
            return Self::EMPTY;
        }
        // A random key per process, so that no file can be crafted to contain collisions.
        static KEY: OnceLock<[u8; 16]> = OnceLock::new();
        let key = KEY.get_or_init(|| {
            use std::hash::{BuildHasher, RandomState};
            let word = || RandomState::new().hash_one(0u8).to_ne_bytes();
            let mut key = [0; 16];
            key[..8].copy_from_slice(&word());
            key[8..].copy_from_slice(&word());
            key
        });
        let mut hasher = SipHasher13::new_with_key(key);
        hasher.write(text.as_bytes());
        // Zero is reserved for the empty line.
        LineKey(hasher.finish128().as_u128().max(1))
    }
}

impl Line for LineKey {
    fn is_blank(&self) -> bool {
        *self == Self::EMPTY
    }
}
