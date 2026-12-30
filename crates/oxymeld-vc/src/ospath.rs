// SPDX-FileCopyrightText: 2001 Python Software Foundation
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later AND Python-2.0.1
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `posixpath` of Python.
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

//! Python's `os.path` functions for POSIX, on raw bytes.
//!
//! `std::path` hides details that the back ends depend on (trailing slashes, `.` parts), so the
//! textual behaviour of Python is reproduced here.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::Path;

fn to_os(bytes: &[u8]) -> OsString {
    OsStr::from_bytes(bytes).to_owned()
}

/// `os.path.split`
pub fn split(path: &OsStr) -> (OsString, OsString) {
    let p = path.as_bytes();
    let i = p.iter().rposition(|&c| c == b'/').map_or(0, |i| i + 1);
    let (mut head, tail) = p.split_at(i);
    if let Some(last) = head.iter().rposition(|&c| c != b'/') {
        head = &head[..=last];
    }
    (to_os(head), to_os(tail))
}

/// `os.path.dirname`
pub fn dirname(path: &OsStr) -> OsString {
    split(path).0
}

/// `os.path.basename`
pub fn basename(path: &OsStr) -> OsString {
    split(path).1
}

/// `os.path.join` for two parts
pub fn join(a: &OsStr, b: &OsStr) -> OsString {
    if b.as_bytes().starts_with(b"/") {
        return b.to_owned();
    }
    let mut out = a.to_owned();
    if !a.is_empty() && !a.as_bytes().ends_with(b"/") {
        out.push("/");
    }
    out.push(b);
    out
}

/// The extension part of `os.path.splitext`, including the dot
pub fn extension(path: &OsStr) -> OsString {
    let p = path.as_bytes();
    let name = &p[p.iter().rposition(|&c| c == b'/').map_or(0, |i| i + 1)..];
    // Leading dots do not start an extension.
    let first = name.iter().position(|&c| c != b'.').unwrap_or(name.len());
    match name.iter().rposition(|&c| c == b'.') {
        Some(dot) if dot > first => to_os(&name[dot..]),
        _ => OsString::new(),
    }
}

/// `os.path.normpath`
pub fn normpath(path: &OsStr) -> OsString {
    let p = path.as_bytes();
    if p.is_empty() {
        return ".".into();
    }
    // POSIX gives exactly two leading slashes a meaning of their own.
    let slashes = match p.iter().take_while(|&&c| c == b'/').count() {
        0 => 0,
        2 => 2,
        _ => 1,
    };
    let mut parts: Vec<&[u8]> = Vec::new();
    for part in p.split(|&c| c == b'/') {
        if part.is_empty() || part == b"." {
            continue;
        }
        if part != b".."
            || (slashes == 0 && parts.is_empty())
            || parts.last().is_some_and(|l| *l == b"..")
        {
            parts.push(part);
        } else {
            parts.pop();
        }
    }
    let mut out = vec![b'/'; slashes];
    out.extend_from_slice(&parts.join(&b'/'));
    if out.is_empty() {
        out.push(b'.');
    }
    OsString::from_vec(out)
}

/// `os.path.abspath`; also what `GFile.get_path()` returns for a non-empty path
pub fn abspath(path: &OsStr) -> OsString {
    if path.as_bytes().starts_with(b"/") {
        return normpath(path);
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| "/".into());
    normpath(&join(cwd.as_os_str(), path))
}

/// `os.path.relpath`
pub fn relpath(path: &OsStr, start: &OsStr) -> OsString {
    let (path, start) = (abspath(path), abspath(start));
    let parts = |p: &OsString| -> Vec<Vec<u8>> {
        p.as_bytes().split(|&c| c == b'/').filter(|s| !s.is_empty()).map(<[u8]>::to_vec).collect()
    };
    let (path, start) = (parts(&path), parts(&start));
    let common = path.iter().zip(&start).take_while(|(a, b)| a == b).count();
    let mut out: Vec<Vec<u8>> = vec![b"..".to_vec(); start.len() - common];
    out.extend_from_slice(&path[common..]);
    if out.is_empty() {
        return ".".into();
    }
    OsString::from_vec(out.join(&b'/'))
}

/// `os.path.isdir`
pub fn isdir(path: &OsStr) -> bool {
    Path::new(path).is_dir()
}

/// `os.path.isfile`
pub fn isfile(path: &OsStr) -> bool {
    Path::new(path).is_file()
}

/// `os.path.exists`: false for a broken symbolic link
pub fn exists(path: &OsStr) -> bool {
    Path::new(path).exists()
}

/// `os.path.lexists`
pub fn lexists(path: &OsStr) -> bool {
    Path::new(path).symlink_metadata().is_ok()
}
