// SPDX-FileCopyrightText: 2002-2006 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2010-2013 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/meldapp.py` of Meld 3.24.1.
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

//! The application and its command line; a port of `meld/meldapp.py`.

use crate::filediff::FileDiff;
use crate::melddoc::{MeldDoc, MeldDocExt};
use crate::preferences::PreferencesDialog;
use crate::template::guard;
use crate::ui::gtkutil::{keep_clipboard, show_uri};
use crate::window::{is_directory, MeldWindow};
use crate::{accelerators, conf};
use gtk::gio::prelude::FileExt as _;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, gio, glib};
use oxymeld_core::i18n::tr;
use oxymeld_core::optparse::{Parsed, Parser};
use std::cell::RefCell;
use std::ffi::{CString, OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;

/// What to do after the command line has been handled.
enum Outcome {
    Exit(i32),
    /// The command ends when this comparison is closed.
    Wait(MeldDoc),
    Open,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct MeldApp;

    #[glib::object_subclass]
    impl ObjectSubclass for MeldApp {
        const NAME: &'static str = "MeldApp";
        type Type = super::MeldApp;
        type ParentType = gtk::Application;
    }

    impl ObjectImpl for MeldApp {}

    impl ApplicationImpl for MeldApp {
        fn startup(&self) {
            self.parent_startup();
            let obj = self.obj();
            accelerators::register_accels(&*obj);
            let add = |name: &str, f: fn(&super::MeldApp)| {
                let action = gio::SimpleAction::new(name, None);
                action.connect_activate(glib::clone!(@weak obj => move |_, _| {
                    guard(|| f(&obj));
                }));
                obj.add_action(&action);
            };
            add("preferences", super::MeldApp::show_preferences);
            add("help", super::MeldApp::show_help);
            add("about", super::MeldApp::show_about);
            add("quit", super::MeldApp::quit_if_possible);
            // Keep clipboard contents after application exit
            keep_clipboard(&gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD));
            obj.new_window();
        }

        fn activate(&self) {
            if let Some(window) = self.obj().active_window() {
                window.present();
            }
        }

        fn command_line(&self, command_line: &gio::ApplicationCommandLine) -> glib::ExitCode {
            let outcome = guard(|| self.obj().handle_command_line(command_line));
            match outcome.unwrap_or(Outcome::Exit(1)) {
                Outcome::Exit(status) => return glib::ExitCode::from(status),
                Outcome::Wait(tab) => {
                    // The guard keeps the application running, the command line the process that
                    // has started this comparison, if that is another one.
                    let waiting = RefCell::new(Some((self.obj().hold(), command_line.clone())));
                    tab.connect_local("close", false, move |args| {
                        if let Some((hold, command_line)) = waiting.take() {
                            drop(hold);
                            command_line.set_exit_status(args[1].get().unwrap_or(0));
                        }
                        None
                    });
                }
                Outcome::Open => {}
            }
            if let Some(window) = self.obj().active_meld_window() {
                if !window.has_pages() {
                    window.append_new_comparison();
                }
            }
            self.obj().activate();
            glib::ExitCode::SUCCESS
        }
    }

    impl GtkApplicationImpl for MeldApp {
        fn window_removed(&self, window: &gtk::Window) {
            self.parent_window_removed(window);
            if self.obj().windows().is_empty() {
                self.obj().quit();
            }
        }
    }
}

glib::wrapper! {
    pub struct MeldApp(ObjectSubclass<imp::MeldApp>)
        @extends gtk::Application, gio::Application,
        @implements gio::ActionGroup, gio::ActionMap;
}

impl Default for MeldApp {
    fn default() -> Self {
        let app: Self = glib::Object::builder()
            .property("application-id", conf::APPLICATION_ID)
            .property("flags", gio::ApplicationFlags::HANDLES_COMMAND_LINE)
            .build();
        glib::set_application_name(conf::APPLICATION_NAME);
        glib::set_prgname(Some(conf::APPLICATION_ID));
        gtk::Window::set_default_icon_name(conf::APPLICATION_ID);
        app.set_resource_base_path(Some(conf::RESOURCE_BASE));
        let provider = gtk::CssProvider::new();
        provider.load_from_resource(&format!("{}/meld.css", conf::RESOURCE_BASE));
        if let Some(screen) = gdk::Screen::default() {
            let priority = gtk::STYLE_PROVIDER_PRIORITY_APPLICATION;
            gtk::StyleContext::add_provider_for_screen(&screen, &provider, priority);
        }
        app
    }
}

impl MeldApp {
    /// Like `run`, which cannot handle arguments that are not UTF-8.
    pub fn run_with_command_line(&self) -> i32 {
        use glib::translate::ToGlibPtr;
        let arguments: Vec<_> = std::env::args_os()
            .map(|a| CString::new(a.into_vec()).expect("arguments cannot contain a zero"))
            .collect();
        let mut pointers: Vec<_> = arguments.iter().map(|a| a.as_ptr().cast_mut()).collect();
        let count = pointers.len() as i32;
        pointers.push(std::ptr::null_mut());
        let app: &gio::Application = self.upcast_ref();
        // SAFETY: GLib copies the list and does not change the texts.
        unsafe { gio::ffi::g_application_run(app.to_glib_none().0, count, pointers.as_mut_ptr()) }
    }
}

/// Bytes that are not valid UTF-8 are represented by these characters, for private use, so that
/// a file name survives being handled as text.
const FIRST_INVALID_BYTE: u32 = 0x10_FE00;

pub(crate) fn to_text(arg: &OsStr) -> String {
    let mut text = String::new();
    for chunk in arg.as_bytes().utf8_chunks() {
        text.push_str(chunk.valid());
        let invalid = chunk.invalid().iter();
        text.extend(invalid.filter_map(|&b| char::from_u32(FIRST_INVALID_BYTE + u32::from(b))));
    }
    text
}

pub(crate) fn from_text(text: &str) -> OsString {
    let mut bytes = Vec::new();
    for c in text.chars() {
        match u32::from(c).checked_sub(FIRST_INVALID_BYTE) {
            Some(b @ 0x80..=0xFF) => bytes.push(b as u8),
            _ => bytes.extend(c.encode_utf8(&mut [0; 4]).as_bytes()),
        }
    }
    OsString::from_vec(bytes)
}

fn print(command_line: &gio::ApplicationCommandLine, text: &str) {
    use glib::translate::ToGlibPtr;
    let text = text.replace('\0', "");
    unsafe {
        gio::ffi::g_application_command_line_print(
            command_line.to_glib_none().0,
            c"%s".as_ptr(),
            ToGlibPtr::<*const std::ffi::c_char>::to_glib_none(&*text).0,
        );
    }
}

/// Finds the file for an argument; None for an empty pane.
fn file_for_arg(
    command_line: &gio::ApplicationCommandLine,
    arg: &str,
) -> Result<Option<gio::File>, String> {
    let name = from_text(arg);
    let file = command_line.create_file_for_arg(&name);
    if !file.query_exists(gio::Cancellable::NONE) {
        // May be a relative path with ':', misinterpreted as a URI
        if let Some(cwd) = command_line.cwd() {
            let relative = gio::File::for_path(cwd).resolve_relative_path(&name);
            if relative.query_exists(gio::Cancellable::NONE) {
                return Ok(Some(relative));
            }
        }
        if arg == "@blank" {
            return Ok(None);
        }
        // Otherwise the file is used all the same, for a better error message.
    }
    if !file.is_native() && file.path().is_none() && is_directory(&file) {
        return Err(tr("remote folder “{}” not supported").replacen("{}", arg, 1));
    }
    Ok(Some(file))
}

fn expand_user(path: &str) -> PathBuf {
    match path.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => {
            let mut home = glib::home_dir().into_os_string();
            home.push(from_text(rest));
            home.into()
        }
        _ => from_text(path).into(),
    }
}

impl MeldApp {
    pub fn active_meld_window(&self) -> Option<MeldWindow> {
        self.active_window().and_downcast()
    }

    fn new_window(&self) -> MeldWindow {
        let window = MeldWindow::default();
        self.add_window(&window);
        window
    }

    fn show_preferences(&self) {
        PreferencesDialog::new(self.active_window().as_ref()).present();
    }

    fn show_help(&self) {
        let uri =
            // The help program is outside of the sandbox of Flatpak and does not find ours.
            if conf::is_uninstalled() || conf::is_flatpak() { "https://meld.app/help/" } else { "help:oxymeld" };
        if let Err(error) = show_uri(uri) {
            glib::g_critical!("oxymeld", "Cannot show help: {error}");
        }
    }

    fn show_about(&self) {
        let builder = gtk::Builder::from_resource("/io/github/peniwize/Oxymeld/ui/about-dialog.ui");
        let Some(dialog) = builder.object::<gtk::AboutDialog>("about-dialog") else { return };
        dialog.set_version(Some(conf::VERSION));
        dialog.set_program_name(conf::APPLICATION_NAME);
        let meld = format!("Meld {} https://meld.app/", conf::MELD_VERSION);
        let source = "Meld source code https://gitlab.gnome.org/GNOME/meld";
        dialog.add_credit_section("Inspired by", &[&meld, source]);
        dialog.add_credit_section(
            "Contains work from Meld by",
            &["Stephen Kennedy", "Kai Willadsen", "Vincent Legoll", "The other Meld authors"],
        );
        dialog.set_logo_icon_name(Some(conf::APPLICATION_ID));
        dialog.set_transient_for(self.active_window().as_ref());
        dialog.run();
        // Nothing uses the dialog after this.
        unsafe { dialog.destroy() };
    }

    fn quit_if_possible(&self) {
        for window in self.windows() {
            if let Ok(window) = window.downcast::<MeldWindow>() {
                if !window.request_close() {
                    return;
                }
            }
        }
        self.quit();
    }

    fn handle_command_line(&self, command_line: &gio::ApplicationCommandLine) -> Outcome {
        let args: Vec<String> =
            command_line.arguments().iter().skip(1).map(|a| to_text(a)).collect();
        // Scripts that use the optional link called `meld` see the version that they expect.
        let is_meld = command_line
            .arguments()
            .first()
            .is_some_and(|a| std::path::Path::new(a).file_name() == Some("meld".as_ref()));
        let version =
            format!("{} ({} {})", conf::MELD_VERSION, conf::APPLICATION_NAME, conf::VERSION);
        let mut parser = if is_meld {
            Parser::new("meld", &version)
        } else {
            Parser::new("oxymeld", conf::VERSION)
        };
        let cwd = command_line.cwd().unwrap_or_default();
        let mut parsed = parser.parse(&args, |arg| cwd.join(from_text(arg)).is_dir());
        let outcome = match parsed.exit_status {
            Some(status) => Outcome::Exit(status),
            None => self.open_comparisons(command_line, &mut parser, &mut parsed),
        };
        for message in &parsed.messages {
            print(command_line, message);
        }
        if parsed.exit_status.is_some() && !command_line.is_remote() {
            self.quit();
        }
        outcome
    }

    fn open_comparisons(
        &self,
        command_line: &gio::ApplicationCommandLine,
        parser: &mut Parser,
        parsed: &mut Parsed,
    ) -> Outcome {
        let options = parsed.options.clone();
        let mut fail = |parsed: &mut Parsed, message: &str| {
            parser.error(parsed, message);
            Outcome::Exit(2)
        };
        let saved = options.comparison_file.clone().filter(|f| !f.is_empty()).or_else(|| {
            match &parsed.args[..] {
                [arg] if arg.ends_with(".meldcmp") => Some(arg.clone()),
                _ => None,
            }
        });
        if let Some(path) = saved {
            let path = command_line.cwd().unwrap_or_default().join(expand_user(&path));
            let uri = gio::File::for_path(path).uri();
            let tab = self.active_meld_window().and_then(|w| w.append_recent(&uri).ok());
            return match tab {
                Some(tab) => Outcome::Wait(tab),
                None => fail(parsed, &tr("Error reading saved comparison file")),
            };
        }

        // At most one window is created per command.  The first command has got one at startup.
        // Later ones get a new one, unless they ask for a new tab.
        let new_window = (command_line.is_remote() && !options.newtab).then(|| self.new_window());
        let comparisons: Vec<_> = std::iter::once(parsed.args.clone())
            .chain(options.diff.clone())
            .filter(|c| !c.is_empty())
            .collect();
        let mut tab: Option<MeldDoc> = None;
        let mut error = None;
        for (i, names) in comparisons.iter().enumerate() {
            let window = new_window.clone().or_else(|| self.active_meld_window());
            let Some(window) = window else { break };
            let files: Result<Vec<_>, _> =
                names.iter().map(|n| file_for_arg(command_line, n)).collect();
            let result = files.and_then(|files| {
                let auto_merge = options.auto_merge && i == 0;
                let opened = window.open_paths(&files, options.auto_compare, auto_merge, i == 0);
                if let (Err(_), Some(window)) = (&opened, &new_window) {
                    self.remove_window(window);
                }
                opened
            });
            match result {
                Err(message) => error = Some(message),
                Ok(opened) => {
                    tab = opened;
                    let Some(doc) = tab.as_ref().filter(|_| i == 0) else { continue };
                    if !options.label.is_empty() {
                        doc.implementation().set_labels(&options.label);
                    }
                    let output = options.outfile.as_ref().filter(|o| !o.is_empty());
                    if let (Some(output), Some(doc)) = (output, doc.downcast_ref::<FileDiff>()) {
                        match file_for_arg(command_line, output) {
                            Ok(Some(file)) => doc.set_merge_output_file(&file),
                            Ok(None) => {}
                            Err(message) => error = Some(message),
                        }
                    }
                }
            }
        }
        if let Some(error) = error {
            if tab.is_none() {
                return fail(parsed, &error);
            }
            println!("{error}");
        }
        match tab.filter(|_| comparisons.len() == 1) {
            Some(tab) => Outcome::Wait(tab),
            None => Outcome::Open,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_survive() {
        for bytes in [&b"plain"[..], b"caf\xc3\xa9", b"caf\xe9 \xff\x80", b"\xc3"] {
            let arg = OsStr::from_bytes(bytes);
            assert_eq!(from_text(&to_text(arg)), arg);
        }
    }
}
