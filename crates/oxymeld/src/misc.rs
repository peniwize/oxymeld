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

//! Dialogs; a port of the part of `meld/misc.py` that uses GTK.

use gtk::prelude::*;
use gtk::{gio, ButtonsType, MessageType, ResponseType};

/// A button of a dialog: label, response and, optionally, a style class.
pub type DialogButton<'a> = (&'a str, ResponseType, Option<&'a str>);

pub enum Buttons<'a> {
    Standard(ButtonsType),
    Custom(&'a [DialogButton<'a>]),
}

/// The window to which a dialog about `widget` belongs; without one, the active window.
pub fn get_modal_parent(widget: Option<&gtk::Widget>) -> Option<gtk::Window> {
    match widget {
        Some(widget) => widget.toplevel().and_downcast(),
        None => gio::Application::default().and_downcast::<gtk::Application>()?.active_window(),
    }
}

/// Tell the user about an error.  A last resort, for errors that are not likely.
///
/// `primary` must be plain text, `secondary` valid markup.
pub fn error_dialog(primary: &str, secondary: &str) -> ResponseType {
    let buttons = Buttons::Standard(ButtonsType::Close);
    modal_dialog(primary, secondary, buttons, None, MessageType::Error)
}

/// Ask the user something that must be known before the program can go on.
///
/// `primary` must be plain text, `secondary` valid markup.
pub fn modal_dialog(
    primary: &str,
    secondary: &str,
    buttons: Buttons,
    parent: Option<&gtk::Widget>,
    message_type: MessageType,
) -> ResponseType {
    let (standard, custom) = match buttons {
        Buttons::Standard(standard) => (standard, &[][..]),
        Buttons::Custom(custom) => (ButtonsType::None, custom),
    };
    let dialog = gtk::MessageDialog::new(
        get_modal_parent(parent).as_ref(),
        gtk::DialogFlags::MODAL | gtk::DialogFlags::DESTROY_WITH_PARENT,
        message_type,
        standard,
        primary,
    );
    dialog.set_secondary_use_markup(true);
    dialog.set_secondary_text(Some(secondary));
    for &(label, response, style_class) in custom {
        let button = dialog.add_button(label, response);
        if let Some(class) = style_class {
            button.style_context().add_class(class);
        }
    }
    let response = dialog.run();
    // Nothing uses the dialog after this.
    unsafe { dialog.destroy() };
    response
}
