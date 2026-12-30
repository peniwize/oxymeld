// SPDX-FileCopyrightText: 2009-2013 Piotr Piastucki <the_leech@users.berlios.de>
// SPDX-FileCopyrightText: 2012-2013 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/matchers/myers.py` of Meld 3.24.1.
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

//! Sequence comparison and three-way merging.

pub mod diffutil;
pub mod merge;
pub mod myers;

/// Python slice semantics for `seq[lo..hi]` with non-negative bounds: clamp, never panic.
pub(crate) fn slice<T>(seq: &[T], lo: i64, hi: i64) -> &[T] {
    let clamp = |v: i64| v.clamp(0, seq.len() as i64) as usize;
    let (lo, hi) = (clamp(lo), clamp(hi));
    &seq[lo..hi.max(lo)]
}
