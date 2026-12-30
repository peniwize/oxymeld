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
use crate::ospath::nt;
use crate::platform::WINDOWS_NAMES;

pub fn all_same<T: PartialEq>(items: impl IntoIterator<Item = T>) -> bool {
    let mut items = items.into_iter();
    let Some(first) = items.next() else { return true };
    items.all(|item| item == first)
}

/// The components of a path as `parts` of Python's `PurePosixPath` or `PureWindowsPath` gives them,
/// and whether the first one is a root or a drive.
fn parts(path: &str, windows: bool) -> (Vec<String>, bool) {
    if windows {
        let path = path.replace('/', r"\");
        let (drive, root, _) = nt::splitroot(path.as_bytes());
        let (drive, rest) = path.split_at(drive.len() + root.len());
        // A share always has a root.
        let is_share = drive.starts_with(r"\\") && !drive.ends_with('\\');
        let drive = if is_share { format!(r"{drive}\") } else { drive.to_owned() };
        let has_drive = !drive.is_empty();
        let rest = rest.split('\\').filter(|p| !p.is_empty() && *p != ".").map(str::to_owned);
        return (has_drive.then_some(drive).into_iter().chain(rest).collect(), has_drive);
    }
    let root = match path.bytes().take_while(|&b| b == b'/').count() {
        0 => None,
        2 => Some("//"),
        _ => Some("/"),
    };
    let rest = path.split('/').filter(|p| !p.is_empty() && *p != ".");
    (root.into_iter().chain(rest).map(str::to_owned).collect(), root.is_some())
}

/// Shorten a list of paths by leaving out what they have in common.
///
/// `/tmp/foo1` and `/tmp/foo2` become `foo1` and `foo2`.  Paths with the same last component
/// are told apart by an indicator: `/a/b/c` and `/a/d/c` become `[b] c` and `[d] c`.
pub fn shorten_names(names: &[String]) -> Vec<String> {
    shorten_names_of(names, WINDOWS_NAMES)
}

/// The same for the names of any system
#[doc(hidden)]
pub fn shorten_names_of(names: &[String], windows: bool) -> Vec<String> {
    let (paths, absolute): (Vec<_>, Vec<_>) = names.iter().map(|n| parts(n, windows)).unzip();
    let same = |a: &str, b: &str| a == b || (windows && nt::same_name(a.as_bytes(), b.as_bytes()));
    let Some(first) = paths.first() else { return Vec::new() };
    // Only a proper parent counts, so the last component is never part of the common part.
    let shortest = paths.iter().map(Vec::len).min().unwrap_or(0);
    let common = (0..shortest.saturating_sub(1))
        .take_while(|&i| paths.iter().all(|p| same(&p[i], &first[i])))
        .count();
    let nothing_in_common = shortest == 0 || (common == 0 && absolute.contains(&true));
    if nothing_in_common {
        return names.to_vec();
    }
    let last = |p: &Vec<String>| p.last().cloned().unwrap_or_default();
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
