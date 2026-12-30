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

//! Message translation through the C library's gettext.
//!
//! `Gtk.Builder` translates `.ui` files with the same C library functions, so binding the
//! domain once covers both the UI files and the strings in the code.

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_ulong};
use std::path::Path;

pub const DOMAIN: &CStr = c"oxymeld";

extern "C" {
    fn bindtextdomain(domain: *const c_char, dirname: *const c_char) -> *mut c_char;
    fn bind_textdomain_codeset(domain: *const c_char, codeset: *const c_char) -> *mut c_char;
    fn textdomain(domain: *const c_char) -> *mut c_char;
    fn dgettext(domain: *const c_char, msgid: *const c_char) -> *mut c_char;
    fn dngettext(
        domain: *const c_char,
        msgid: *const c_char,
        msgid_plural: *const c_char,
        n: c_ulong,
    ) -> *mut c_char;
}

/// Set the process locale from the environment and bind the `oxymeld` text domain.
///
/// Returns false if the environment names a locale the system does not have, in which case the
/// "C" locale is used.
pub fn init(locale_dir: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    // SAFETY: all arguments are valid NUL-terminated strings; called before threads start.
    unsafe {
        let mut ok = true;
        if libc::setlocale(libc::LC_ALL, c"".as_ptr()).is_null() {
            ok = false;
            libc::setlocale(libc::LC_ALL, c"C".as_ptr());
        }
        if let Ok(dir) = CString::new(locale_dir.as_os_str().as_bytes()) {
            bindtextdomain(DOMAIN.as_ptr(), dir.as_ptr());
        }
        bind_textdomain_codeset(DOMAIN.as_ptr(), c"UTF-8".as_ptr());
        textdomain(DOMAIN.as_ptr());
        ok
    }
}

/// Translate a message (Python's `_`).
pub fn tr(msgid: &str) -> String {
    // The empty msgid returns the catalogue header, which nobody wants.
    let Ok(id) = CString::new(msgid) else { return msgid.to_owned() };
    if msgid.is_empty() {
        return String::new();
    }
    // SAFETY: valid strings; the result is owned by the C library and copied at once.
    unsafe { CStr::from_ptr(dgettext(DOMAIN.as_ptr(), id.as_ptr())) }.to_string_lossy().into_owned()
}

/// Translate a message with a plural form (Python's `ngettext`).
pub fn ntr(singular: &str, plural: &str, n: u64) -> String {
    let (Ok(s), Ok(p)) = (CString::new(singular), CString::new(plural)) else {
        return if n == 1 { singular } else { plural }.to_owned();
    };
    // SAFETY: as in `tr`.
    unsafe { CStr::from_ptr(dngettext(DOMAIN.as_ptr(), s.as_ptr(), p.as_ptr(), n as c_ulong)) }
        .to_string_lossy()
        .into_owned()
}
