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

//! Showing time, size and permissions of a file; a port of `meld/ui/cellrenderers.py`.

use glib::subclass::types::ClassStruct;
use glib::Properties;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use std::cell::Cell;
use std::ffi::{CStr, CString};

/// Times up to this one mean that there is none.
const MIN_TIMESTAMP: f64 = -2147483648.0;

/// Whole seconds in local time; None if Python's `datetime` cannot represent it.
fn local_time(timestamp: f64) -> Option<libc::tm> {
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
    // SAFETY: the structure is only valid data, and localtime_r fills it.
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&seconds, &mut tm).as_ref()?;
        tm
    };
    (1..=9999).contains(&(tm.tm_year + 1900)).then_some(tm)
}

/// In the language of the user, e.g. "Tue 29 Dec 2026 16:36:25"
pub fn format_date(timestamp: f64) -> String {
    let Some(tm) = local_time(timestamp) else { return String::new() };
    let format: &CStr = c"%a %d %b %Y %H:%M:%S";
    let mut buffer = [0u8; 256];
    // SAFETY: the buffer is passed with its size, and strftime terminates the text.
    let size =
        unsafe { libc::strftime(buffer.as_mut_ptr().cast(), buffer.len(), format.as_ptr(), &tm) };
    CString::new(&buffer[..size])
        .map(|text| text.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// E.g. "2026-12-29T16:36:25"
pub fn format_iso_date(timestamp: f64) -> String {
    let Some(tm) = local_time(timestamp) else { return String::new() };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    )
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

mod imp {
    use super::*;

    #[derive(Properties)]
    #[properties(wrapper_type = super::CellRendererDate)]
    pub struct CellRendererDate {
        /// Seconds since 1970; `MIN_TIMESTAMP` or less for none
        #[property(get, set = Self::set_timestamp)]
        timestamp: Cell<f64>,
    }

    impl Default for CellRendererDate {
        fn default() -> Self {
            CellRendererDate { timestamp: Cell::new(MIN_TIMESTAMP) }
        }
    }

    /// Lets the subclass show another format.
    #[repr(C)]
    pub struct DateClass {
        parent: gtk::ffi::GtkCellRendererTextClass,
        pub format: fn(f64) -> String,
    }

    unsafe impl ClassStruct for DateClass {
        type Type = CellRendererDate;
    }

    #[glib::object_subclass]
    impl ObjectSubclass for CellRendererDate {
        const NAME: &'static str = "CellRendererDate";
        type Type = super::CellRendererDate;
        type ParentType = gtk::CellRendererText;
        type Class = DateClass;

        fn class_init(class: &mut DateClass) {
            class.format = format_date;
        }
    }

    #[glib::derived_properties]
    impl ObjectImpl for CellRendererDate {}
    impl CellRendererImpl for CellRendererDate {}
    impl CellRendererTextImpl for CellRendererDate {}

    impl CellRendererDate {
        fn set_timestamp(&self, value: f64) {
            if value == self.timestamp.replace(value) {
                return;
            }
            let format = self.obj().class().as_ref().format;
            let text = if value <= MIN_TIMESTAMP { String::new() } else { format(value) };
            self.obj().set_property("markup", text);
        }
    }

    unsafe impl<T: CellRendererTextImpl> IsSubclassable<T> for super::CellRendererDate {}

    #[derive(Default)]
    pub struct CellRendererISODate;

    #[glib::object_subclass]
    impl ObjectSubclass for CellRendererISODate {
        const NAME: &'static str = "CellRendererISODate";
        type Type = super::CellRendererISODate;
        type ParentType = super::CellRendererDate;

        fn class_init(class: &mut Self::Class) {
            let parent: &mut glib::Class<super::CellRendererDate> = class;
            parent.as_mut().format = format_iso_date;
        }
    }

    impl ObjectImpl for CellRendererISODate {}
    impl CellRendererImpl for CellRendererISODate {}
    impl CellRendererTextImpl for CellRendererISODate {}
}

mod size_imp {
    use super::*;

    #[derive(Properties)]
    #[properties(wrapper_type = super::CellRendererByteSize)]
    pub struct CellRendererByteSize {
        #[property(get, set = Self::set_bytesize, minimum = i64::MIN)]
        bytesize: Cell<i64>,
    }

    impl Default for CellRendererByteSize {
        fn default() -> Self {
            CellRendererByteSize { bytesize: Cell::new(-1) }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for CellRendererByteSize {
        const NAME: &'static str = "CellRendererByteSize";
        type Type = super::CellRendererByteSize;
        type ParentType = gtk::CellRendererText;
    }

    #[glib::derived_properties]
    impl ObjectImpl for CellRendererByteSize {}
    impl CellRendererImpl for CellRendererByteSize {}
    impl CellRendererTextImpl for CellRendererByteSize {}

    impl CellRendererByteSize {
        fn set_bytesize(&self, value: i64) {
            if value != self.bytesize.replace(value) {
                self.obj().set_property("markup", format_size(value));
            }
        }
    }
}

mod mode_imp {
    use super::*;

    #[derive(Properties)]
    #[properties(wrapper_type = super::CellRendererFileMode)]
    pub struct CellRendererFileMode {
        #[property(get, set = Self::set_file_mode, minimum = i32::MIN)]
        file_mode: Cell<i32>,
    }

    impl Default for CellRendererFileMode {
        fn default() -> Self {
            CellRendererFileMode { file_mode: Cell::new(-1) }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for CellRendererFileMode {
        const NAME: &'static str = "CellRendererFileMode";
        type Type = super::CellRendererFileMode;
        type ParentType = gtk::CellRendererText;
    }

    #[glib::derived_properties]
    impl ObjectImpl for CellRendererFileMode {}
    impl CellRendererImpl for CellRendererFileMode {}
    impl CellRendererTextImpl for CellRendererFileMode {}

    impl CellRendererFileMode {
        fn set_file_mode(&self, value: i32) {
            if value != self.file_mode.replace(value) {
                self.obj().set_property("markup", format_mode(value));
            }
        }
    }
}

glib::wrapper! {
    pub struct CellRendererDate(ObjectSubclass<imp::CellRendererDate>)
        @extends gtk::CellRendererText, gtk::CellRenderer;
}

glib::wrapper! {
    pub struct CellRendererISODate(ObjectSubclass<imp::CellRendererISODate>)
        @extends CellRendererDate, gtk::CellRendererText, gtk::CellRenderer;
}

glib::wrapper! {
    pub struct CellRendererByteSize(ObjectSubclass<size_imp::CellRendererByteSize>)
        @extends gtk::CellRendererText, gtk::CellRenderer;
}

glib::wrapper! {
    pub struct CellRendererFileMode(ObjectSubclass<mode_imp::CellRendererFileMode>)
        @extends gtk::CellRendererText, gtk::CellRenderer;
}
