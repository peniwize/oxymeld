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

//! Python's `os.path` functions, on raw bytes: `posixpath`, or on Windows `ntpath`.
//!
//! `std::path` hides details that the back ends depend on (trailing slashes, `.` parts), so the
//! textual behaviour of Python is reproduced here.

use std::ffi::{OsStr, OsString};
use std::path::Path;

use crate::platform::{bytes, from_bytes, WINDOWS_NAMES};

pub mod nt;

/// What separates the parts of a path; the functions here use it for their results.
pub const SEPARATOR: &str = if WINDOWS_NAMES { "\\" } else { "/" };

/// Whether this byte separates the parts of a path.
pub const fn is_separator(c: u8) -> bool {
    c == b'/' || (WINDOWS_NAMES && c == b'\\')
}

/// The path with "/" between its parts, as version control systems show it everywhere
pub fn with_slashes(path: OsString) -> OsString {
    if !WINDOWS_NAMES {
        return path;
    }
    let slashes = |&c: &u8| if c == b'\\' { b'/' } else { c };
    from_bytes(bytes(&path).iter().map(slashes).collect::<Vec<_>>())
}

/// The path with the usual separator of this system, from one that may have "/"
pub fn native(path: OsString) -> OsString {
    if !WINDOWS_NAMES {
        return path;
    }
    let native = |&c: &u8| if c == b'/' { b'\\' } else { c };
    from_bytes(bytes(&path).iter().map(native).collect::<Vec<_>>())
}

/// Whether `path` is the folder `parent`, or anything in it; both are absolute and normal.
pub fn is_under(path: &OsStr, parent: &OsStr) -> bool {
    let (path, parent) = (bytes(path), bytes(parent));
    match path.strip_prefix(parent) {
        Some([]) => true,
        Some([next, ..]) => parent.last().is_some_and(|&c| is_separator(c)) || is_separator(*next),
        None => false,
    }
}

/// `os.path.split`
pub fn split(path: &OsStr) -> (OsString, OsString) {
    let p = bytes(path);
    if WINDOWS_NAMES {
        let (head, tail) = nt::split(p);
        return (from_bytes(head), from_bytes(tail));
    }
    let i = p.iter().rposition(|&c| c == b'/').map_or(0, |i| i + 1);
    let (mut head, tail) = p.split_at(i);
    if let Some(last) = head.iter().rposition(|&c| c != b'/') {
        head = &head[..=last];
    }
    (from_bytes(head), from_bytes(tail))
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
    if WINDOWS_NAMES {
        return from_bytes(nt::join(bytes(a), bytes(b)));
    }
    if bytes(b).starts_with(b"/") {
        return b.to_owned();
    }
    let mut out = a.to_owned();
    if !a.is_empty() && !bytes(a).ends_with(b"/") {
        out.push("/");
    }
    out.push(b);
    out
}

/// The extension part of `os.path.splitext`, including the dot
pub fn extension(path: &OsStr) -> OsString {
    let p = bytes(path);
    let name = &p[p.iter().rposition(|&c| is_separator(c)).map_or(0, |i| i + 1)..];
    // Leading dots do not start an extension.
    let first = name.iter().position(|&c| c != b'.').unwrap_or(name.len());
    match name.iter().rposition(|&c| c == b'.') {
        Some(dot) if dot > first => from_bytes(&name[dot..]),
        _ => OsString::new(),
    }
}

/// `os.path.normpath`
pub fn normpath(path: &OsStr) -> OsString {
    let p = bytes(path);
    if WINDOWS_NAMES {
        return from_bytes(nt::normpath(p));
    }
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
    from_bytes(out)
}

/// `os.path.abspath`; also what `GFile.get_path()` returns for a non-empty path
pub fn abspath(path: &OsStr) -> OsString {
    if WINDOWS_NAMES {
        // The system knows the current folder of each drive.
        let path = normpath(path);
        return std::path::absolute(&path).map_or(path, Into::into);
    }
    if bytes(path).starts_with(b"/") {
        return normpath(path);
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| "/".into());
    normpath(&join(cwd.as_os_str(), path))
}

/// `os.path.relpath`
pub fn relpath(path: &OsStr, start: &OsStr) -> OsString {
    let (path, start) = (abspath(path), abspath(start));
    if WINDOWS_NAMES {
        return from_bytes(nt::relpath(bytes(&path), bytes(&start)));
    }
    let parts = |p: &OsString| -> Vec<Vec<u8>> {
        bytes(p).split(|&c| c == b'/').filter(|s| !s.is_empty()).map(<[u8]>::to_vec).collect()
    };
    let (path, start) = (parts(&path), parts(&start));
    let common = path.iter().zip(&start).take_while(|(a, b)| a == b).count();
    let mut out: Vec<Vec<u8>> = vec![b"..".to_vec(); start.len() - common];
    out.extend_from_slice(&path[common..]);
    if out.is_empty() {
        return ".".into();
    }
    from_bytes(out.join(&b'/'))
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
