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

//! Measures the default text filters of Meld on a large text.
//!
//!     cargo run --release -p pyre --example speed [megabytes] [text file to write]
//!
//! The text can be written to a file, to measure Python with the same one.

use pyre::misc::{apply_text_filters, apply_text_filters_bytes};
use pyre::{BytesRegex, Flags, Regex};
use std::time::Instant;

const FILTERS: [(&str, &str); 7] = [
    ("CVS/SVN Keywords", r"\$\w+(:[^\n$]+)?\$"),
    ("C++ Comment", "//.*"),
    ("C Comment", r"/\*.*?\*/"),
    ("All Whitespace", r"[ \t\r\f\v]*"),
    ("Leading Whitespace", r"^[ \t\r\f\v]*"),
    ("Trailing Whitespace", r"[ \t\r\f\v]*$"),
    ("Script Comment", "#.*"),
];

const LINES: [&str; 8] = [
    "#include <stdio.h>\n",
    "/* $Id: main.c 1.2 $ */\n",
    "\n",
    "int main(int argc, char **argv) {\n",
    "    // print the arguments, naïvely\n",
    "    for (int i = 0; i < argc; i++)   \n",
    "\t\tprintf(\"%d: %s\\n\", i, argv[i]); /* one per line */\n",
    "}\n",
];

fn main() {
    let mut args = std::env::args().skip(1);
    let size: usize = args.next().map_or(100, |n| n.parse().unwrap()) * 1_000_000;
    let mut text = String::with_capacity(size + 100);
    let mut line = 0;
    while text.len() < size {
        text += LINES[line % LINES.len()];
        line += 1;
    }
    if let Some(path) = args.next() {
        std::fs::write(path, &text).unwrap();
    }

    let measure = |name: &str, run: &dyn Fn() -> (usize, usize)| {
        let start = Instant::now();
        let (ranges, left) = run();
        let time = start.elapsed().as_secs_f64();
        println!("{name:30} {time:6.2} s, {ranges} ranges, {left} bytes left");
    };
    let mut all = (Vec::new(), Vec::new());
    for (name, pattern) in FILTERS {
        let regex = Regex::new(pattern, Flags::MULTILINE).unwrap();
        measure(&format!("{name} (str)"), &|| {
            let result = apply_text_filters(&text, [&regex]).unwrap();
            (result.ranges.len(), result.text.len())
        });
        all.0.push(regex);
        let regex = BytesRegex::new(pattern.as_bytes(), Flags::MULTILINE).unwrap();
        measure(&format!("{name} (bytes)"), &|| {
            let result = apply_text_filters_bytes(text.as_bytes(), [&regex]).unwrap();
            (result.ranges.len(), result.text.len())
        });
        all.1.push(regex);
    }
    measure("all (str)", &|| {
        let result = apply_text_filters(&text, &all.0).unwrap();
        (result.ranges.len(), result.text.len())
    });
    measure("all (bytes)", &|| {
        let result = apply_text_filters_bytes(text.as_bytes(), &all.1).unwrap();
        (result.ranges.len(), result.text.len())
    });
}
