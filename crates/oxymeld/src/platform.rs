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

#[cfg(target_os = "macos")]
mod macos;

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

/// What tells the libraries in an application folder of macOS where their files are
const LIBRARY_FILES: [(&str, &str); 2] =
    [("GDK_PIXBUF_MODULE_FILE", "loaders.cache"), ("FONTCONFIG_FILE", "fonts.conf")];

/// Prepare the libraries on macOS.  Call this before they are used and other threads start.
pub fn set_up_libraries() {
    #[cfg(target_os = "macos")]
    {
        macos::follow_link();
        macos::accept_texts();
    }
    if !cfg!(target_os = "macos") || crate::conf::is_uninstalled() {
        return;
    }
    add_folders_of_programs();
    let Some(share) = crate::conf::data_dir().parent() else { return };
    let mut dirs = share.as_os_str().to_owned();
    dirs.push(":");
    let others = std::env::var_os("XDG_DATA_DIRS").filter(|dirs| !dirs.is_empty());
    dirs.push(others.unwrap_or_else(|| "/usr/local/share:/usr/share".into()));
    std::env::set_var("XDG_DATA_DIRS", dirs);
    for (variable, name) in LIBRARY_FILES {
        let file = share.with_file_name(name);
        if file.exists() {
            std::env::set_var(variable, file);
        }
    }
}

/// Find the programs that the user has installed, also if Oxymeld was not started in a terminal:
/// then macOS only gives the folders of its own programs.
fn add_folders_of_programs() {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut folders: Vec<PathBuf> = std::env::split_paths(&path).collect();
    for folder in ["/usr/local/bin", "/opt/homebrew/bin", "/opt/local/bin"].map(PathBuf::from) {
        if !folders.contains(&folder) && folder.is_dir() {
            folders.push(folder);
        }
    }
    if let Ok(path) = std::env::join_paths(folders) {
        std::env::set_var("PATH", path);
    }
}

/// Do not let another program use the files of the libraries in the application folder.
pub fn hide_library_files(command: &mut std::process::Command) {
    if cfg!(target_os = "macos") && !crate::conf::is_uninstalled() {
        for (variable, _) in LIBRARY_FILES {
            command.env_remove(variable);
        }
    }
}

/// Share copied texts with other programs, where GTK does not do it.  Call this after GTK is
/// initialized.
pub fn set_up_clipboard() {
    #[cfg(target_os = "macos")]
    macos::offer_texts();
}

/// Whether a file with this content type is a text.
pub fn is_text(file: &gio::File, content_type: &str) -> bool {
    if gio::content_type_is_mime_type(content_type, "text/plain") {
        return true;
    }
    // Windows and macOS do not know the types of many texts, such as source code.
    cfg!(any(windows, target_os = "macos")) && file.path().is_some_and(|p| starts_with_text(&p))
}

fn starts_with_text(path: &std::path::Path) -> bool {
    use std::io::Read;
    let mut start = Vec::new();
    let read = std::fs::File::open(path).and_then(|f| f.take(4096).read_to_end(&mut start));
    let is_utf8 = match std::str::from_utf8(&start) {
        Ok(_) => true,
        // The last character may be cut.
        Err(error) => error.error_len().is_none(),
    };
    read.is_ok() && is_utf8 && !start.contains(&0)
}

/// Whether the desktop opens files with a message to the program, and not with its arguments
pub const OPEN_FILES: gio::ApplicationFlags = if cfg!(target_os = "macos") {
    gio::ApplicationFlags::HANDLES_OPEN
} else {
    gio::ApplicationFlags::empty()
};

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_of_files() {
        let folder = std::env::temp_dir().join(format!("oxymeld types {}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let picture =
            gtk::gdk_pixbuf::Pixbuf::new(gtk::gdk_pixbuf::Colorspace::Rgb, false, 8, 2, 2);
        let picture = picture.unwrap().save_to_bufferv("png", &[]).unwrap();
        let cases: [(&str, &[u8], bool, bool); 6] = [
            ("a.txt", "é\n".as_bytes(), true, false),
            ("a.py", b"import os\n", true, false),
            ("a.rs", b"fn main() {}\n", true, false),
            ("a.json", b"{}\n", true, false),
            ("a.png", &picture, false, true),
            ("a.pdf", b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n", false, false),
        ];
        for (name, content, text, image) in cases {
            let path = folder.join(name);
            std::fs::write(&path, content).unwrap();
            let file = gio::File::for_path(&path);
            let flags = gio::FileQueryInfoFlags::NONE;
            let info = file.query_info("standard::content-type", flags, gio::Cancellable::NONE);
            let content_type = info.unwrap().content_type().unwrap();
            assert_eq!(is_text(&file, &content_type), text, "{name}: {content_type}");
            assert_eq!(crate::imagediff::files_are_images(&[Some(file)]), image, "{name}");
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
