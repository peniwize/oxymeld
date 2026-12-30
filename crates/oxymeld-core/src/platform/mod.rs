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

//! Everything that depends on the operating system.
//!
//! `unix.rs` (Linux, macOS and others) and `windows.rs` have the same functions.  What needs GLib
//! is in `platform.rs` of the crate `oxymeld`.  No other file uses `std::os`, `libc` or `cfg` for an
//! operating system; `tools/check_platform.sh` checks that, and that all variants compile.

use std::ffi::OsStr;

mod gettext;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

pub(crate) use gettext::*;
#[cfg(unix)]
pub use unix::*;
#[cfg(windows)]
pub use windows::*;

/// The kinds of files in the mode, which are the same everywhere (as in Python's `stat`)
pub const S_IFMT: u32 = 0o170000;
pub const S_IFDIR: u32 = 0o040000;
pub const S_IFREG: u32 = 0o100000;

/// The bytes of a name.  They are UTF-8, except for names that are not valid text; ASCII
/// characters are always themselves.
pub fn bytes(name: &OsStr) -> &[u8] {
    name.as_encoded_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::process::{Command, Stdio};

    #[test]
    fn names() {
        for text in ["", "a/b", "ä€🎉"] {
            assert_eq!(bytes(OsStr::new(text)), text.as_bytes());
            assert_eq!(from_bytes(text), text);
        }
    }

    #[test]
    fn files() {
        let dir = std::env::temp_dir().join(format!("oxymeld-platform-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a"), dir.join("b"));
        close(create_private(&a).unwrap()).unwrap();
        assert!(create_private(&a).is_err());
        fs::write(&b, "b").unwrap();

        let id = |path: &std::path::Path| file_id(path, &fs::metadata(path).unwrap()).unwrap();
        assert_eq!(id(&a), id(&dir.join(".").join("a")));
        assert_ne!(id(&a), id(&b));

        let metadata = fs::metadata(&a).unwrap();
        assert_eq!(mode(&metadata) & S_IFMT, S_IFREG);
        assert_eq!(mode(&fs::metadata(&dir).unwrap()) & S_IFMT, S_IFDIR);
        assert!(!is_fifo(&metadata));
        set_read_only(&a).unwrap();
        assert!(fs::metadata(&a).unwrap().permissions().readonly());

        copy_metadata(&a, &b).unwrap();
        let copied = fs::metadata(&b).unwrap();
        assert_eq!(modified(&copied), modified(&metadata));
        assert!(copied.permissions().readonly());
        fs::remove_file(&a).unwrap();
        fs::remove_file(&b).unwrap();
        fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn errors() {
        let error = fs::metadata("no such file").unwrap_err();
        assert_eq!(error.raw_os_error(), Some(error_codes::NOT_FOUND));
        let text = error_text(error_codes::NOT_FOUND);
        assert!(!text.is_empty() && !text.contains("os error"), "{text}");
    }

    #[test]
    fn processes() {
        // Waits for its input
        let mut command = Command::new(if cfg!(windows) { "more" } else { "cat" });
        hide_console(&mut command);
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
        terminate(&mut child);
        assert_ne!(exit_number(child.wait().unwrap()), 0);
    }
}
