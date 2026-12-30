// SPDX-FileCopyrightText: 2002-2006 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2009 Vincent Legoll <vincent.legoll@gmail.com>
// SPDX-FileCopyrightText: 2012-2013 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/misc.py` of Meld 3.24.1.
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

//! Small helpers; the parts of `meld/misc.py` that do not need GTK.

use crate::i18n::tr;

pub fn all_same<T: PartialEq>(items: impl IntoIterator<Item = T>) -> bool {
    let mut items = items.into_iter();
    let Some(first) = items.next() else { return true };
    items.all(|item| item == first)
}

/// The components of a path as Python's `PurePosixPath.parts` gives them.
fn parts(path: &str) -> Vec<&str> {
    let root = match path.bytes().take_while(|&b| b == b'/').count() {
        0 => None,
        2 => Some("//"),
        _ => Some("/"),
    };
    root.into_iter().chain(path.split('/').filter(|p| !p.is_empty() && *p != ".")).collect()
}

/// Shorten a list of paths by leaving out what they have in common.
///
/// `/tmp/foo1` and `/tmp/foo2` become `foo1` and `foo2`.  Paths with the same last component
/// are told apart by an indicator: `/a/b/c` and `/a/d/c` become `[b] c` and `[d] c`.
pub fn shorten_names(names: &[String]) -> Vec<String> {
    let paths: Vec<_> = names.iter().map(|n| parts(n)).collect();
    let Some(first) = paths.first() else { return Vec::new() };
    let absolute = |p: &[&str]| p.first().is_some_and(|c| c.starts_with('/'));
    // Only a proper parent counts, so the last component is never part of the common part.
    let shortest = paths.iter().map(Vec::len).min().unwrap_or(0);
    let common = (0..shortest.saturating_sub(1))
        .take_while(|&i| paths.iter().all(|p| p[i] == first[i]))
        .count();
    let nothing_in_common = shortest == 0 || (common == 0 && paths.iter().any(|p| absolute(p)));
    if nothing_in_common {
        return names.to_vec();
    }
    let last = |p: &Vec<&str>| p.last().copied().unwrap_or_default().to_owned();
    let basenames: Vec<String> = paths.iter().map(last).collect();
    if all_same(&basenames) {
        return paths
            .iter()
            .zip(basenames)
            .map(|(p, name)| match p.len() - common {
                0 | 1 => name,
                _ => format!("[{}] {name}", p[common]),
            })
            .collect();
    }
    basenames.into_iter().map(|n| if n.is_empty() { tr("[None]") } else { n }).collect()
}

/// Where on the screen (0 is the top, 1 the bottom) panes are aligned when scrolling.
///
/// Normally in the middle, but moving to the top and the bottom in the first and last half
/// screen, so that both ends of documents of different length can be seen.
pub fn calc_syncpoint(value: f64, lower: f64, upper: f64, page_size: f64) -> f64 {
    let half_a_screen = page_size / 2.0;
    if half_a_screen <= 0.0 {
        return 0.0;
    }
    let first_scale = (value - lower) / half_a_screen;
    let bottom = upper - 1.5 * page_size;
    let last_scale = (value - bottom) / half_a_screen;
    0.5 * first_scale.min(1.0) + 0.5 * last_scale.max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same() {
        assert!(all_same::<i32>([]) && all_same([1]) && all_same([0, 0, 0]));
        assert!(!all_same([0, 1]) && !all_same([0, 0, 1]) && !all_same([1, 0, 0]));
    }

    #[test]
    fn names() {
        let check = |names: &[&str], expected: &[&str]| {
            let names: Vec<_> = names.iter().map(|s| s.to_string()).collect();
            assert_eq!(shorten_names(&names), expected);
        };
        check(&["/tmp/foo1", "/tmp/foo2"], &["foo1", "foo2"]);
        check(&["/tmp/foo1", "/tmp/foo2", "/tmp/foo3"], &["foo1", "foo2", "foo3"]);
        check(&["/tmp/bar/foo1", "/tmp/woo/foo2"], &["foo1", "foo2"]);
        check(&["/tmp/bar/foo1", "/tmp/woo/foo1"], &["[bar] foo1", "[woo] foo1"]);
        check(
            &["/tmp/bar/foo1", "/tmp/woo/foo1", "/tmp/ree/foo1"],
            &["[bar] foo1", "[woo] foo1", "[ree] foo1"],
        );
        check(&["/tmp/bar/deep/deep", "/tmp/bar/shallow"], &["deep", "shallow"]);
        check(
            &["/tmp/bar/deep/deep/foo1", "/tmp/bar/shallow/foo1"],
            &["[deep] foo1", "[shallow] foo1"],
        );
        check(&["/tmp/bar/subdir/subsub", "/tmp/bar/"], &["subsub", "bar"]);
        check(&["nothing in", "common"], &["nothing in", "common"]);
        check(&["<unnamed>", "/tmp/real/path"], &["<unnamed>", "/tmp/real/path"]);
    }

    #[test]
    fn syncpoint() {
        for (value, lower, upper, expected) in [
            (0.0, 0.0, 1000.0, 0.0),
            (0.0, 100.0, 1000.0, 0.0),
            (25.0, 0.0, 1000.0, 0.25),
            (50.0, 0.0, 1000.0, 0.5),
            (25.0, 25.0, 1000.0, 0.0),
            (50.0, 25.0, 1000.0, 0.25),
            (500.0, 0.0, 1000.0, 0.5),
            (850.0, 0.0, 1000.0, 0.5),
            (875.0, 0.0, 1000.0, 0.75),
            (900.0, 0.0, 1000.0, 1.0),
            (1100.0, 0.0, 1000.0, 1.0),
        ] {
            // A GtkAdjustment clamps its value, which upstream's test relies on.
            let value = f64::clamp(value, lower, upper - 100.0);
            assert_eq!(calc_syncpoint(value, lower, upper, 100.0), expected);
        }
    }
}
