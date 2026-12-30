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

//! Behaviour that does not need a comparison with Python for each run.

use pyre::{BytesRegex, ErrorKind, Flags, Regex};

fn is_send_sync_clone<T: Send + Sync + Clone + 'static>() {}

#[test]
fn traits() {
    is_send_sync_clone::<Regex>();
    is_send_sync_clone::<BytesRegex>();
}

/// The limits are the ones of Python 3.15 for `re.compile()` at the top level
/// of a script (`python3 -I -c ...`).
#[test]
fn nesting() {
    let nested = |prefix: &str, open: &str, close: &str, n: usize| {
        let pattern = prefix.to_string() + &open.repeat(n) + &close.repeat(n);
        Regex::new(&pattern, Flags::NONE).map_err(|e| e.kind)
    };
    for (prefix, open, close, limit) in [
        ("", "(", ")", 495),
        ("", "(?:a", "b)*", 495),
        ("", "(?=a", ")", 495),
        ("", "(?>a", ")", 495),
        ("", "(a|", ")", 495),
        ("()", "(?(1)a", ")", 990),
    ] {
        assert!(nested(prefix, open, close, limit).is_ok(), "{open}");
        let error = nested(prefix, open, close, limit + 1).err();
        assert_eq!(error, Some(ErrorKind::Recursion), "{open}");
        // This must not overflow the stack.
        assert!(nested(prefix, open, close, 100_000).is_err(), "{open}");
    }
}

/// Backtracking uses the heap.
#[test]
fn deep_backtracking() {
    let text = "ab".repeat(200_000);
    for pattern in ["(?:ab)*c", "(?:a|b)*c", "(a|b)*$", "(?:a|b)*?$", "(?:a|b)*+$"] {
        let regex = Regex::new(&format!("^{pattern}"), Flags::NONE).unwrap();
        let expected = if pattern.ends_with('c') { None } else { Some((0, text.len())) };
        let span = regex.find_iter(&text).next().map(|m| m.span());
        assert_eq!(span, expected, "{pattern}");
    }
}

#[test]
fn iterator_is_fused() {
    let regex = Regex::new("a*", Flags::NONE).unwrap();
    let mut iter = regex.find_iter("ba");
    let spans: Vec<_> = iter.by_ref().map(|m| m.span()).collect();
    assert_eq!(spans, [(0, 0), (1, 2), (2, 2)]);
    assert_eq!(iter.next(), None);
    assert_eq!(iter.error(), None);
}

#[test]
fn errors() {
    let error = Regex::new(r"a\xfoo", Flags::MULTILINE).unwrap_err();
    assert_eq!(error.to_string(), r"incomplete escape \xf at position 1");
    assert_eq!(error.position, Some(1));
}
