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

//! The functions of gettext: part of the C library on Linux, a library of their own elsewhere.
//!
//! GtkBuilder uses the same library, so that a domain has to be bound only once.

use std::ffi::{c_char, c_int, c_ulong, CStr};
use std::path::Path;

#[cfg_attr(any(target_os = "macos", windows), link(name = "intl"))]
extern "C" {
    #[cfg(not(windows))]
    #[cfg_attr(target_os = "macos", link_name = "libintl_bindtextdomain")]
    fn bindtextdomain(domain: *const c_char, dirname: *const c_char) -> *mut c_char;
    #[cfg(windows)]
    #[link_name = "libintl_wbindtextdomain"]
    fn wbindtextdomain(domain: *const c_char, dirname: *const u16) -> *mut u16;
    #[cfg_attr(any(target_os = "macos", windows), link_name = "libintl_bind_textdomain_codeset")]
    fn bind_textdomain_codeset(domain: *const c_char, codeset: *const c_char) -> *mut c_char;
    #[cfg_attr(any(target_os = "macos", windows), link_name = "libintl_textdomain")]
    fn textdomain(domain: *const c_char) -> *mut c_char;
    #[cfg_attr(any(target_os = "macos", windows), link_name = "libintl_dgettext")]
    pub(crate) fn dgettext(domain: *const c_char, msgid: *const c_char) -> *mut c_char;
    #[cfg_attr(any(target_os = "macos", windows), link_name = "libintl_dngettext")]
    pub(crate) fn dngettext(
        domain: *const c_char,
        msgid: *const c_char,
        msgid_plural: *const c_char,
        n: c_ulong,
    ) -> *mut c_char;
    #[cfg_attr(any(target_os = "macos", windows), link_name = "libintl_setlocale")]
    fn setlocale(category: c_int, locale: *const c_char) -> *mut c_char;
}

/// Use the language of the environment, or "C" and return false if the system does not have it.
pub(crate) fn set_locale() -> bool {
    // SAFETY: valid strings; called before threads start.
    unsafe {
        if setlocale(libc::LC_ALL, c"".as_ptr()).is_null() {
            setlocale(libc::LC_ALL, c"C".as_ptr());
            return false;
        }
    }
    true
}

/// Find translations of the domain in this folder, and use the domain by default.
pub(crate) fn bind_domain(domain: &CStr, folder: &Path) {
    // SAFETY: valid strings, which are copied.
    unsafe {
        #[cfg(not(windows))]
        if let Ok(folder) = std::ffi::CString::new(super::bytes(folder.as_os_str())) {
            bindtextdomain(domain.as_ptr(), folder.as_ptr());
        }
        #[cfg(windows)]
        wbindtextdomain(domain.as_ptr(), super::windows::wide(folder).as_ptr());
        bind_textdomain_codeset(domain.as_ptr(), c"UTF-8".as_ptr());
        textdomain(domain.as_ptr());
    }
}
