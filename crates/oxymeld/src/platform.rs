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

//! What depends on the operating system and needs GLib.  The rest is in `oxymeld_core::platform`.

use gtk::prelude::*;
use gtk::{gio, glib};
use std::ffi::OsString;
use std::path::PathBuf;

/// The keyboard shortcut for this system, with "<Primary>" for the usual modifier key.
pub fn accelerator(accel: &str) -> String {
    let primary = if cfg!(target_os = "macos") { "<Meta>" } else { "<Control>" };
    accel.replace("<Primary>", primary)
}

/// Whether the usual modifier key is one of these.
pub fn is_primary_key(key: gtk::gdk::Key) -> bool {
    use gtk::gdk::Key;
    if cfg!(target_os = "macos") {
        matches!(key, Key::Meta_L | Key::Meta_R)
    } else {
        matches!(key, Key::Control_L | Key::Control_R)
    }
}

/// The largest size with which a window should open, if the system does not limit it itself
pub fn largest_window(window: &gtk::Window) -> Option<(i32, i32)> {
    // The bar of Windows, and the distance to the edge of the screen
    const RESERVED: i32 = 100;
    if !cfg!(windows) {
        return None;
    }
    let monitors = WidgetExt::display(window).monitors();
    let sizes = monitors.iter::<gtk::gdk::Monitor>().flatten().map(|m| {
        let area = m.geometry();
        (area.width(), area.height() - RESERVED)
    });
    sizes.max_by_key(|(width, height)| width * height)
}

/// The folder with data, relative to the one above that of the program
pub const SHARE: &str = if cfg!(target_os = "macos") { "Resources/share" } else { "share" };

/// The path of this program, also if it was started through a link.
pub fn program() -> Option<PathBuf> {
    let path = std::env::current_exe().ok()?;
    // Elsewhere the system has followed links already.
    if cfg!(target_os = "macos") {
        path.canonicalize().ok()
    } else {
        Some(path)
    }
}

/// Let the libraries in an application folder of macOS find their files in it.  Call this before
/// they are used and other threads start.
pub fn set_up_libraries() {
    if !cfg!(target_os = "macos") || crate::conf::is_uninstalled() {
        return;
    }
    let Some(share) = crate::conf::data_dir().parent() else { return };
    let mut dirs = share.as_os_str().to_owned();
    dirs.push(":");
    let others = std::env::var_os("XDG_DATA_DIRS").filter(|dirs| !dirs.is_empty());
    dirs.push(others.unwrap_or_else(|| "/usr/local/share:/usr/share".into()));
    std::env::set_var("XDG_DATA_DIRS", dirs);
    let loaders = share.with_file_name("loaders.cache");
    if loaders.exists() {
        std::env::set_var("GDK_PIXBUF_MODULE_FILE", loaders);
    }
}

/// Whether the desktop has a program that shows installed help.
pub const HAS_HELP: bool = cfg!(not(any(windows, target_os = "macos")));

/// Where Meld keeps what the user has entered before
pub fn meld_history_file() -> PathBuf {
    if cfg!(windows) {
        return PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default())
            .join("Meld/history.ini");
    }
    glib::user_config_dir().join("meld/history.ini")
}

/// The program to start for the first word of a command.  Windows itself only finds `NAME.exe`,
/// but the command of some editors is a script, such as `code.cmd`.
pub fn find_program(name: OsString) -> OsString {
    if !cfg!(windows) {
        return name;
    }
    glib::find_program_in_path(&name).map_or(name, OsString::from)
}

/// Whether the program is a script, for which Windows opens a console that shows nothing.
pub fn is_console_script(program: &std::ffi::OsStr) -> bool {
    let extension = std::path::Path::new(program).extension();
    cfg!(windows)
        && extension.is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
}

/// Call the function when the user ends the program with Ctrl+C in the terminal.
///
/// On Windows the program ends at once.
pub fn on_interrupt(mut f: impl FnMut() + 'static) {
    #[cfg(unix)]
    glib_unix::unix_signal_add_local(2, move || {
        f();
        glib::ControlFlow::Continue
    });
    #[cfg(windows)]
    let _ = &mut f;
}

/// Run an application with the arguments of the program, also those that are not UTF-8, which `run`
/// of the bindings cannot handle.
pub fn run_application(app: &impl IsA<gio::Application>) -> i32 {
    use glib::translate::ToGlibPtr;
    use oxymeld_core::platform::bytes;
    use std::ffi::CString;
    // On Windows GLib gets them from the system itself.
    let arguments: Vec<_> = std::env::args_os()
        .map(|a| CString::new(bytes(&a)).expect("arguments cannot contain a zero"))
        .collect();
    let mut pointers: Vec<_> = arguments.iter().map(|a| a.as_ptr().cast_mut()).collect();
    let count = pointers.len() as i32;
    pointers.push(std::ptr::null_mut());
    let app: &gio::Application = app.upcast_ref();
    // SAFETY: GLib copies the list and does not change the texts.
    unsafe { gio::ffi::g_application_run(app.to_glib_none().0, count, pointers.as_mut_ptr()) }
}
