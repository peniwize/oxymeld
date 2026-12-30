// SPDX-FileCopyrightText: 2002-2006 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2009 Vincent Legoll <vincent.legoll@gmail.com>
// SPDX-FileCopyrightText: 2012-2013 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/misc.py` of Meld 3.24.1.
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

//! Dialogs, and handlers that survive errors; a port of the part of `meld/misc.py` that uses GTK.

use adw::prelude::*;
use adw::ResponseAppearance;
use gtk::{gio, glib};
use std::future::Future;
use std::panic::{catch_unwind, AssertUnwindSafe};

/// Run a signal handler.  A panic in it is reported by the panic hook and then ignored, like an
/// exception in Python: unwinding into C code would abort the program and lose unsaved work.
pub fn guard<R>(f: impl FnOnce() -> R) -> Option<R> {
    catch_unwind(AssertUnwindSafe(f)).ok()
}

/// Run something that has to wait, for example for an answer of the user.
///
/// GTK 4 has no functions that wait for a dialog.
pub fn spawn(future: impl Future<Output = ()> + 'static) {
    glib::spawn_future_local(future);
}

/// The answer of a dialog that the user has closed without choosing one.
pub const CANCEL: &str = "cancel";

/// An answer to a question: its name, the label of its button and how that looks.
pub type Answer<'a> = (&'a str, &'a str, ResponseAppearance);

/// The window to which a dialog without another parent belongs.
pub fn active_window() -> Option<gtk::Window> {
    gio::Application::default().and_downcast::<gtk::Application>()?.active_window()
}

/// A dialog with a question.  `body` must be valid markup.
pub fn question(heading: &str, body: &str, answers: &[Answer]) -> adw::AlertDialog {
    let dialog = adw::AlertDialog::new(Some(heading), Some(body));
    dialog.set_body_use_markup(true);
    dialog.set_close_response(CANCEL);
    for &(name, label, appearance) in answers {
        dialog.add_response(name, label);
        dialog.set_response_appearance(name, appearance);
        if appearance == ResponseAppearance::Suggested {
            dialog.set_default_response(Some(name));
        }
    }
    dialog
}

/// Show a dialog and wait for the name of the chosen answer.
pub async fn ask(dialog: adw::AlertDialog, parent: Option<&impl IsA<gtk::Widget>>) -> String {
    let parent = parent.map(|p| p.clone().upcast::<gtk::Widget>());
    let parent = parent.filter(|p| p.root().is_some()).or_else(|| active_window().and_upcast());
    dialog.choose_future(parent.as_ref()).await.into()
}

/// Tell the user about an error, and wait until the message is closed.
///
/// `primary` must be plain text, `secondary` valid markup.
pub async fn show_error(parent: Option<&impl IsA<gtk::Widget>>, primary: &str, secondary: &str) {
    // A text of GTK, which has it in more languages
    let close = gtk::glib::dgettext(Some("gtk40"), "_Close");
    let answers = [(CANCEL, &close[..], ResponseAppearance::Default)];
    ask(question(primary, secondary, &answers), parent).await;
}

/// Tell the user about an error, without waiting.
///
/// `primary` must be plain text, `secondary` valid markup.
pub fn error_dialog(primary: &str, secondary: &str) {
    let (primary, secondary) = (primary.to_owned(), secondary.to_owned());
    spawn(async move { show_error(None::<&gtk::Widget>, &primary, &secondary).await });
}
