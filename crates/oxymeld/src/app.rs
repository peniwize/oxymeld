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
use crate::misc::{error_dialog, guard, spawn};
use crate::platform;
use crate::preferences;
use crate::ui::gtkutil::show_uri;
use crate::window::{is_directory, MeldWindow};
use crate::{accelerators, conf, style};
use adw::prelude::*;
use adw::subclass::prelude::*;
use gtk::{gio, glib};
use oxymeld_core::i18n::tr;
use oxymeld_core::optparse::{Parsed, Parser};
use oxymeld_core::platform::{bytes, from_bytes};
use std::cell::RefCell;
use std::ffi::{OsStr, OsString};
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
        type ParentType = adw::Application;
    }

    impl ObjectImpl for MeldApp {}

    impl ApplicationImpl for MeldApp {
        fn startup(&self) {
            self.parent_startup();
            // Loads its style sheet, too.
            sourceview5::init();
            let obj = self.obj();
            accelerators::register_accels(&*obj);
            let add = |name: &str, f: fn(&super::MeldApp)| {
                let action = gio::SimpleAction::new(name, None);
                let weak = obj.downgrade();
                action.connect_activate(move |_, _| {
                    if let Some(app) = weak.upgrade() {
                        guard(|| f(&app));
                    }
                });
                obj.add_action(&action);
            };
            add("preferences", super::MeldApp::show_preferences);
            add("help", super::MeldApp::show_help);
            add("about", super::MeldApp::show_about);
            add("quit", super::MeldApp::quit_if_possible);
            obj.new_window();
        }

        fn activate(&self) {
            if let Some(window) = self.obj().active_window() {
                window.present();
            }
        }

        fn open(&self, files: &[gio::File], _hint: &str) {
            guard(|| self.obj().open_files(files));
        }

        fn command_line(&self, command_line: &gio::ApplicationCommandLine) -> glib::ExitCode {
            let outcome = guard(|| self.obj().handle_command_line(command_line));
            match outcome.unwrap_or(Outcome::Exit(1)) {
                Outcome::Exit(status) => return glib::ExitCode::from(status as u8),
                Outcome::Wait(tab) => {
                    // The guard keeps the application running, the command line the process that
                    // has started this comparison, if that is another one.
                    let waiting = RefCell::new(Some((self.obj().hold(), command_line.clone())));
                    tab.connect_local("close", false, move |args| {
                        if let Some((hold, command_line)) = waiting.take() {
                            drop(hold);
                            let status = args[1].get::<i32>().unwrap_or(0);
                            command_line.set_exit_code(glib::ExitCode::from(status as u8));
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

    impl AdwApplicationImpl for MeldApp {}
}

glib::wrapper! {
    pub struct MeldApp(ObjectSubclass<imp::MeldApp>)
        @extends adw::Application, gtk::Application, gio::Application,
        @implements gio::ActionGroup, gio::ActionMap;
}

impl Default for MeldApp {
    fn default() -> Self {
        let app: Self = glib::Object::builder()
            .property("application-id", conf::APPLICATION_ID)
            .property("flags", gio::ApplicationFlags::HANDLES_COMMAND_LINE | platform::OPEN_FILES)
            .build();
        glib::set_application_name(conf::APPLICATION_NAME);
        glib::set_prgname(Some(conf::APPLICATION_ID));
        gtk::Window::set_default_icon_name(conf::APPLICATION_ID);
        app.set_resource_base_path(Some(conf::RESOURCE_BASE));
        let provider = gtk::CssProvider::new();
        provider.load_from_resource(&format!("{}/meld.css", conf::RESOURCE_BASE));
        style::add_provider(&provider);
        app
    }
}

/// Bytes that are not valid UTF-8 are represented by these characters, for private use, so that
/// a file name survives being handled as text.
const FIRST_INVALID_BYTE: u32 = 0x10_FE00;

pub(crate) fn to_text(arg: &OsStr) -> String {
    let mut text = String::new();
    for chunk in bytes(arg).utf8_chunks() {
        text.push_str(chunk.valid());
        let invalid = chunk.invalid().iter();
        text.extend(invalid.filter_map(|&b| char::from_u32(FIRST_INVALID_BYTE + u32::from(b))));
    }
    text
}

pub(crate) fn from_text(text: &str) -> OsString {
    let mut name = Vec::new();
    for c in text.chars() {
        match u32::from(c).checked_sub(FIRST_INVALID_BYTE) {
            Some(b @ 0x80..=0xFF) => name.push(b as u8),
            _ => name.extend(c.encode_utf8(&mut [0; 4]).as_bytes()),
        }
    }
    from_bytes(name)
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
        Some(rest) if rest.is_empty() || rest.starts_with(std::path::is_separator) => {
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
        preferences::show(self.active_window().as_ref());
    }

    fn show_help(&self) {
        let uri =
            // The help program is outside of the sandbox of Flatpak and does not find ours.
            if conf::is_uninstalled() || conf::is_flatpak() || !platform::HAS_HELP { "https://meld.app/help/" } else { "help:oxymeld" };
        show_uri(uri);
    }

    fn show_about(&self) {
        let dialog = adw::AboutDialog::builder()
            .application_name(conf::APPLICATION_NAME)
            .application_icon(conf::APPLICATION_ID)
            .version(conf::VERSION)
            .developer_name("The Oxymeld authors")
            .comments(
                "Visual diff and merge tool\n\n\
                Inspired by Meld 3.24.1 and rewritten in Rust.\n\
                An independent project, not affiliated with Meld.",
            )
            .copyright(
                "Copyright © 2026 The Oxymeld authors\n\
                Portions copyright © 2002–2024 The Meld authors",
            )
            .website("https://github.com/peniwize/oxymeld")
            .license_type(gtk::License::Gpl20)
            .build();
        // The catalogues have the names of the translators as the translation of this.
        let translators = tr("translator-credits");
        if translators != "translator-credits" {
            dialog.set_translator_credits(&translators);
        }
        let meld = format!("Meld {} https://meld.app/", conf::MELD_VERSION);
        let source = "Meld source code https://gitlab.gnome.org/GNOME/meld";
        dialog.add_credit_section(Some("Inspired by"), &[&meld, source]);
        dialog.add_credit_section(
            Some("Contains work from Meld by"),
            &["Stephen Kennedy", "Kai Willadsen", "Vincent Legoll", "The other Meld authors"],
        );
        dialog.present(self.active_window().as_ref());
    }

    fn quit_if_possible(&self) {
        let app = self.clone();
        spawn(async move {
            for window in app.windows() {
                if let Ok(window) = window.downcast::<MeldWindow>() {
                    if !window.close_all().await {
                        return;
                    }
                }
            }
            app.quit();
        });
    }

    fn open_files(&self, files: &[gio::File]) {
        let window = self.active_meld_window().unwrap_or_else(|| self.new_window());
        if let Err(message) = window.open_files(files) {
            error_dialog(&message, "");
        }
        window.present();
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
        for name in [&b"plain"[..], b"caf\xc3\xa9", b"caf\xe9 \xff\x80", b"\xc3"] {
            let arg = from_bytes(name);
            assert_eq!(from_text(&to_text(&arg)), arg);
        }
    }
}
