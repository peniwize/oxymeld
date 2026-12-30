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

//! Asynchronous loading and saving of buffers, which the bindings of GtkSourceView lack.

use crate::misc::guard;
use glib::ffi::gpointer;
use glib::gobject_ffi::GObject;
use glib::translate::*;
use gtk::gio::ffi::GAsyncResult;
use gtk::{gio, glib};
use sourceview5::{Encoding, FileLoader, FileSaver};

type Progress = Box<dyn Fn(i64, i64)>;
type Finished<T> = Box<dyn FnOnce(&T, Result<(), glib::Error>)>;

unsafe extern "C" fn on_progress(current: i64, total: i64, data: gpointer) {
    let progress = &*(data as *const Progress);
    guard(|| progress(current, total));
}

unsafe extern "C" fn drop_progress(data: gpointer) {
    drop(Box::from_raw(data as *mut Progress));
}

fn into_data<T>(value: T) -> gpointer {
    Box::into_raw(Box::new(value)) as gpointer
}

/// The encoding that has been found, or None if no text has been loaded.  The function of the
/// bindings does not expect that.
pub fn detected_encoding(loader: &FileLoader) -> Option<Encoding> {
    unsafe {
        from_glib_none(sourceview5::ffi::gtk_source_file_loader_get_encoding(
            loader.to_glib_none().0,
        ))
    }
}

pub fn set_candidate_encodings(loader: &FileLoader, encodings: &[Encoding]) {
    unsafe {
        let mut list = std::ptr::null_mut();
        for encoding in encodings.iter().rev() {
            // The list is only read; encodings are constant and live forever.
            let encoding: *mut sourceview5::ffi::GtkSourceEncoding = encoding.to_glib_none().0;
            list = glib::ffi::g_slist_prepend(list, encoding as gpointer);
        }
        sourceview5::ffi::gtk_source_file_loader_set_candidate_encodings(
            loader.to_glib_none().0,
            list,
        );
        glib::ffi::g_slist_free(list);
    }
}

/// Load a file.  `progress` is called with the bytes read so far and in total.
pub fn load(
    loader: &FileLoader,
    cancellable: &gio::Cancellable,
    progress: impl Fn(i64, i64) + 'static,
    finished: impl FnOnce(&FileLoader, Result<(), glib::Error>) + 'static,
) {
    unsafe extern "C" fn ready(loader: *mut GObject, result: *mut GAsyncResult, data: gpointer) {
        let finished = Box::from_raw(data as *mut Finished<FileLoader>);
        let loader = loader as *mut sourceview5::ffi::GtkSourceFileLoader;
        let mut error = std::ptr::null_mut();
        sourceview5::ffi::gtk_source_file_loader_load_finish(loader, result, &mut error);
        let result = if error.is_null() { Ok(()) } else { Err(from_glib_full(error)) };
        guard(|| finished(&from_glib_none(loader), result));
    }
    let finished: Finished<FileLoader> = Box::new(finished);
    unsafe {
        sourceview5::ffi::gtk_source_file_loader_load_async(
            loader.to_glib_none().0,
            glib::ffi::G_PRIORITY_HIGH,
            cancellable.to_glib_none().0,
            Some(on_progress),
            into_data::<Progress>(Box::new(progress)),
            Some(drop_progress),
            Some(ready),
            into_data(finished),
        );
    }
}

/// Save a file.
pub fn save(
    saver: &FileSaver,
    finished: impl FnOnce(&FileSaver, Result<(), glib::Error>) + 'static,
) {
    unsafe extern "C" fn ready(saver: *mut GObject, result: *mut GAsyncResult, data: gpointer) {
        let finished = Box::from_raw(data as *mut Finished<FileSaver>);
        let saver = saver as *mut sourceview5::ffi::GtkSourceFileSaver;
        let mut error = std::ptr::null_mut();
        sourceview5::ffi::gtk_source_file_saver_save_finish(saver, result, &mut error);
        let result = if error.is_null() { Ok(()) } else { Err(from_glib_full(error)) };
        guard(|| finished(&from_glib_none(saver), result));
    }
    let finished: Finished<FileSaver> = Box::new(finished);
    unsafe {
        sourceview5::ffi::gtk_source_file_saver_save_async(
            saver.to_glib_none().0,
            glib::ffi::G_PRIORITY_HIGH,
            std::ptr::null_mut(),
            None,
            std::ptr::null_mut(),
            None,
            Some(ready),
            into_data(finished),
        );
    }
}
