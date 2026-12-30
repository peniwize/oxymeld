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

//! `bench_diff <file a> <file b>`: time and memory of comparing two files.
use oxymeld_core::line::LineKey;
use oxymeld_core::matchers::myers::line_differences;
use std::time::Instant;

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let read = |p: &str| -> Vec<LineKey> {
        std::fs::read_to_string(p).unwrap().split('\n').map(LineKey::new).collect()
    };
    let start = Instant::now();
    let (a, b) = (read(&args[1]), read(&args[2]));
    let keyed = start.elapsed();
    let diffs = line_differences(&a, &b, &|| true).unwrap();
    println!("lines {} keys {keyed:?} total {:?} chunks {}", a.len(), start.elapsed(), diffs.len());
}
