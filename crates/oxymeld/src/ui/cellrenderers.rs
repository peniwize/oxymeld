// SPDX-FileCopyrightText: 2016 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/ui/cellrenderers.py` of Meld 3.24.1.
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

//! Time, size and permissions of a file as text; a port of `meld/ui/cellrenderers.py`.

use gtk::glib;

/// Whole seconds in local time; None if Python's `datetime` cannot represent it.
fn local_time(timestamp: f64) -> Option<glib::DateTime> {
    if !timestamp.is_finite() {
        return None;
    }
    // Python rounds to microseconds, which can give the next second.
    let microseconds = (timestamp.fract() * 1e6).round_ties_even();
    let mut seconds = timestamp.trunc() as i64;
    if microseconds >= 1e6 {
        seconds += 1;
    } else if microseconds < 0.0 {
        seconds -= 1;
    }
    glib::DateTime::from_unix_local(seconds).ok()
}

fn format_time(timestamp: f64, format: &str) -> String {
    let text = local_time(timestamp).and_then(|time| time.format(format).ok());
    text.map(Into::into).unwrap_or_default()
}

/// In the language of the user, e.g. "Tue 29 Dec 2026 16:36:25"
pub fn format_date(timestamp: f64) -> String {
    format_time(timestamp, "%a %d %b %Y %H:%M:%S")
}

/// E.g. "2026-12-29T16:36:25"
pub fn format_iso_date(timestamp: f64) -> String {
    format_time(timestamp, "%Y-%m-%dT%H:%M:%S")
}

/// E.g. "12.3 kB"; nothing for -1
pub fn format_size(bytes: i64) -> String {
    const UNITS: [&str; 9] = ["B", "kB", "MB", "GB", "TB", "PB", "EB", "ZB", "YB"];
    if bytes == -1 {
        return String::new();
    }
    let mut size = bytes as f64;
    let mut unit = 0;
    while size > 1000.0 && unit < UNITS.len() - 1 {
        size /= 1000.0;
        unit += 1;
    }
    if unit > 0 {
        format!("{size:.1} {}", UNITS[unit])
    } else {
        format!("{bytes} {}", UNITS[0])
    }
}

/// E.g. "rw-r--r--"; nothing for -1
pub fn format_mode(mode: i32) -> String {
    if mode == -1 {
        return String::new();
    }
    let bit = |i: usize| if mode >> (8 - i) & 1 == 1 { b"rwx"[i % 3] as char } else { '-' };
    (0..9).map(bit).collect()
}
