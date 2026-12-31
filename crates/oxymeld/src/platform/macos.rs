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

//! Starting through a link, and the clipboard.
//!
//! GTK gives a text the type "text/plain;charset=utf-8", and lets GLib translate that for macOS.
//! But GLib knows no type of macOS for it, and makes one up that no other program understands: texts
//! could neither be copied to other programs nor be pasted from them.

use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use std::ffi::{c_char, c_void, CStr, CString};
use std::mem::transmute;
use std::sync::OnceLock;

type Id = *mut c_void;
type GetTypes = unsafe extern "C" fn(Id, Id) -> Id;

#[link(name = "objc")]
extern "C" {
    fn objc_getClass(name: *const c_char) -> Id;
    fn sel_registerName(name: *const c_char) -> Id;
    fn class_getInstanceMethod(class: Id, selector: Id) -> Id;
    fn method_setImplementation(method: Id, implementation: GetTypes) -> Option<GetTypes>;
    fn objc_msgSend();
    fn objc_autoreleasePoolPush() -> Id;
    fn objc_autoreleasePoolPop(pool: Id);
}

#[link(name = "AppKit", kind = "framework")]
extern "C" {
    /// The type of texts, an `NSString`
    static NSPasteboardTypeString: Id;
}

const TEXT: &str = "text/plain;charset=utf-8";

/// If the program was started through a link, start it again without.  Otherwise macOS does not see
/// that it belongs to the application, which has the name for the menu and the settings.
pub fn follow_link() {
    use std::os::unix::process::CommandExt;
    let (Ok(path), Some(program)) = (std::env::current_exe(), super::program()) else { return };
    if path != program {
        // This only returns if it fails; then go on as we are.
        let _ = std::process::Command::new(program).args(std::env::args_os().skip(1)).exec();
    }
}

/// `[object message]`
unsafe fn send(object: Id, message: &CStr) -> Id {
    let function: unsafe extern "C" fn(Id, Id) -> Id = transmute(objc_msgSend as *const ());
    function(object, sel_registerName(message.as_ptr()))
}

/// `[object message:argument]`
unsafe fn send_with(object: Id, message: &CStr, argument: Id) -> Id {
    let function: unsafe extern "C" fn(Id, Id, Id) -> Id = transmute(objc_msgSend as *const ());
    function(object, sel_registerName(message.as_ptr()), argument)
}

/// `[object message:first with:second]`, for any names
unsafe fn send_with_two(object: Id, message: &CStr, first: Id, second: Id) -> Id {
    let function: unsafe extern "C" fn(Id, Id, Id, Id) -> Id = transmute(objc_msgSend as *const ());
    function(object, sel_registerName(message.as_ptr()), first, second)
}

/// `[array containsObject:object]`
unsafe fn contains(array: Id, object: Id) -> bool {
    let function: unsafe extern "C" fn(Id, Id, Id) -> i8 = transmute(objc_msgSend as *const ());
    function(array, sel_registerName(c"containsObject:".as_ptr()), object) != 0
}

/// A new `NSString`, which lives as long as the current pool; null if the text is too long
unsafe fn string(text: &str) -> Id {
    let function: unsafe extern "C" fn(Id, Id, *const c_char, usize, usize) -> Id =
        transmute(objc_msgSend as *const ());
    const UTF_8: usize = 4;
    let new = send(objc_getClass(c"NSString".as_ptr()), c"alloc");
    let init = sel_registerName(c"initWithBytes:length:encoding:".as_ptr());
    send(function(new, init, text.as_ptr().cast(), text.len(), UTF_8), c"autorelease")
}

static GET_TYPES: OnceLock<GetTypes> = OnceLock::new();
/// What GLib makes of the type of texts
static TEXT_FOR_GTK: OnceLock<CString> = OnceLock::new();

/// `[NSPasteboard types]`, with the type for which GTK looks if there is a text
unsafe extern "C" fn types(this: Id, selector: Id) -> Id {
    let Some(original) = GET_TYPES.get() else { return std::ptr::null_mut() };
    let types = original(this, selector);
    let Some(name) = TEXT_FOR_GTK.get().and_then(|n| n.to_str().ok()) else { return types };
    if types.is_null() || !contains(types, NSPasteboardTypeString) {
        return types;
    }
    let name = string(name);
    if name.is_null() || contains(types, name) {
        return types;
    }
    send_with(types, c"arrayByAddingObject:", name)
}

/// Let GTK find the texts of other programs.  Call this before GTK is initialized.
pub fn accept_texts() {
    let Some(name) = gio::content_type_from_mime_type(TEXT) else { return };
    let Ok(name) = CString::new(name.as_str()) else { return };
    if GET_TYPES.get().is_some() || TEXT_FOR_GTK.set(name).is_err() {
        return;
    }
    // SAFETY: the class and its method exist in all versions of macOS, and the new function has the
    // same type as the old one.  No other thread uses the class yet.
    unsafe {
        let class = objc_getClass(c"NSPasteboard".as_ptr());
        let method = class_getInstanceMethod(class, sel_registerName(c"types".as_ptr()));
        if method.is_null() {
            return;
        }
        if let Some(original) = method_setImplementation(method, types) {
            let _ = GET_TYPES.set(original);
        }
    }
}

/// Let other programs find the texts that are copied here.  Call this after GTK is initialized.
pub fn offer_texts() {
    let Some(display) = gdk::Display::default() else { return };
    display.clipboard().connect_changed(|clipboard| {
        let clipboard = clipboard.clone();
        // GTK writes to the clipboard of the system only after this.
        glib::spawn_future_local(async move {
            let Some(content) = own_content(&clipboard) else { return };
            let Ok(Some(text)) = clipboard.read_text_future().await else { return };
            // Something else may have been copied meanwhile.
            if own_content(&clipboard) == Some(content) {
                add_text(&text);
            }
        });
    });
}

fn own_content(clipboard: &gdk::Clipboard) -> Option<gdk::ContentProvider> {
    clipboard.content().filter(|_| clipboard.is_local())
}

/// Add the text to what is in the clipboard.
fn add_text(text: &str) {
    // SAFETY: the messages have these arguments, and everything new lives until the pool ends.
    unsafe {
        let pool = objc_autoreleasePoolPush();
        let clipboard = send(objc_getClass(c"NSPasteboard".as_ptr()), c"generalPasteboard");
        let text = string(text);
        if !clipboard.is_null() && !text.is_null() {
            let class = objc_getClass(c"NSArray".as_ptr());
            let types = send_with(class, c"arrayWithObject:", NSPasteboardTypeString);
            // Unlike other ways to write, this does not make GTK think that another program did it.
            send_with_two(clipboard, c"addTypes:owner:", types, std::ptr::null_mut());
            send_with_two(clipboard, c"setString:forType:", text, NSPasteboardTypeString);
        }
        objc_autoreleasePoolPop(pool);
    }
}
