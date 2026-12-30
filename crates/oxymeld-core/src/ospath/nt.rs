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

//! Python's `ntpath`: the names of files on Windows.
//!
//! This does not depend on the system, so that it can be compared with Python everywhere.

const fn is_separator(c: u8) -> bool {
    matches!(c, b'/' | b'\\')
}

/// Drive or share, the separator after it, and the rest (`ntpath.splitroot`)
pub fn splitroot(p: &[u8]) -> (&[u8], &[u8], &[u8]) {
    let separator = |at: usize| p.get(at).copied().is_some_and(is_separator);
    let find = |from: usize| (from..p.len()).find(|&i| separator(i));
    let (drive, root) = if separator(0) && separator(1) {
        // `\\server\share`, `\\?\UNC\server\share`, `\\.\device`
        let is_long = p.get(..8).is_some_and(|start| {
            let expected = br"\\?\UNC\";
            let normal =
                start.iter().map(|&c| if c == b'/' { b'\\' } else { c.to_ascii_uppercase() });
            normal.eq(expected.iter().copied())
        });
        match find(if is_long { 8 } else { 2 }).and_then(|i| find(i + 1)) {
            Some(end) => (end, 1),
            None => (p.len(), 0),
        }
    } else if separator(0) {
        (0, 1)
    } else if p.get(1) == Some(&b':') {
        (2, usize::from(separator(2)))
    } else {
        (0, 0)
    };
    (&p[..drive], &p[drive..drive + root], &p[drive + root..])
}

/// `ntpath.split`
pub fn split(p: &[u8]) -> (&[u8], &[u8]) {
    let (_, _, rest) = splitroot(p);
    let start = p.len() - rest.len();
    let name = rest.iter().rposition(|&c| is_separator(c)).map_or(0, |i| i + 1);
    let folder = rest[..name].iter().rposition(|&c| !is_separator(c)).map_or(0, |i| i + 1);
    (&p[..start + folder], &rest[name..])
}

/// `ntpath.join` for two parts
pub fn join(a: &[u8], b: &[u8]) -> Vec<u8> {
    let (a_drive, a_root, a_rest) = splitroot(a);
    let (b_drive, b_root, b_rest) = splitroot(b);
    let mut drive = a_drive;
    let other_drive = !b_drive.is_empty() && !same_name(a_drive, b_drive);
    if !b_drive.is_empty() {
        drive = b_drive;
    }
    let (root, rest) = if !b_root.is_empty() || other_drive {
        (b_root, b_rest.to_vec())
    } else {
        let mut rest = a_rest.to_vec();
        if rest.last().is_some_and(|&c| !is_separator(c)) {
            rest.push(b'\\');
        }
        rest.extend_from_slice(b_rest);
        (a_root, rest)
    };
    let mut out = drive.to_vec();
    out.extend_from_slice(root);
    // Between a share and a name
    let ends = |c: &u8| is_separator(*c) || *c == b':';
    if !rest.is_empty() && root.is_empty() && drive.last().is_some_and(|c| !ends(c)) {
        out.push(b'\\');
    }
    out.extend(rest);
    out
}

/// `ntpath.normpath`
pub fn normpath(p: &[u8]) -> Vec<u8> {
    let p: Vec<u8> = p.iter().map(|&c| if c == b'/' { b'\\' } else { c }).collect();
    let (drive, root, rest) = splitroot(&p);
    let mut parts: Vec<&[u8]> = Vec::new();
    for part in rest.split(|&c| c == b'\\') {
        match part {
            b"" | b"." => {}
            b".." if parts.last().is_some_and(|last| *last != b"..") => {
                parts.pop();
            }
            b".." if parts.is_empty() && !root.is_empty() => {}
            _ => parts.push(part),
        }
    }
    let mut out = [drive, root].concat();
    out.extend(parts.join(&b'\\'));
    if out.is_empty() {
        out.push(b'.');
    }
    out
}

/// `ntpath.relpath` for absolute, normal paths
///
/// There is no relative path to another drive, which is an error in Python; this gives the path
/// itself.
pub fn relpath(path: &[u8], start: &[u8]) -> Vec<u8> {
    let (path_drive, _, path_rest) = splitroot(path);
    let (start_drive, _, start_rest) = splitroot(start);
    if !same_name(path_drive, start_drive) {
        return path.to_vec();
    }
    let parts = |rest: &'_ [u8]| -> Vec<Vec<u8>> {
        rest.split(|&c| c == b'\\').filter(|s| !s.is_empty()).map(<[u8]>::to_vec).collect()
    };
    let (path, start) = (parts(path_rest), parts(start_rest));
    let common = path.iter().zip(&start).take_while(|(a, b)| same_name(a, b)).count();
    let mut out: Vec<Vec<u8>> = vec![b"..".to_vec(); start.len() - common];
    out.extend_from_slice(&path[common..]);
    if out.is_empty() {
        return b".".to_vec();
    }
    out.join(&b'\\')
}

/// Whether Windows takes these names for the same; it ignores the case of letters.
pub fn same_name(a: &[u8], b: &[u8]) -> bool {
    let lower = |name| String::from_utf8_lossy(name).to_lowercase();
    a == b || lower(a) == lower(b)
}
