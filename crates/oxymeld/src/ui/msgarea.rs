// SPDX-FileCopyrightText: 2007,2008 Colin Walters <walters@verbum.org>
// SPDX-FileCopyrightText: 2013 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/ui/msgarea.py` of Meld 3.24.1.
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

//! Messages shown above a pane; a port of `meld/ui/msgarea.py`.

use crate::misc::guard;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{glib, pango, Orientation};
use oxymeld_core::i18n::tr;
use std::cell::Cell;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct MsgAreaController {
        pub msg_id: Cell<Option<u32>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MsgAreaController {
        const NAME: &'static str = "MsgAreaController";
        type Type = super::MsgAreaController;
        type ParentType = gtk::Box;
    }

    impl ObjectImpl for MsgAreaController {}
    impl WidgetImpl for MsgAreaController {}
    impl BoxImpl for MsgAreaController {}
}

glib::wrapper! {
    /// The place for at most one message
    pub struct MsgAreaController(ObjectSubclass<imp::MsgAreaController>)
        @extends gtk::Box, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Orientable;
}

impl Default for MsgAreaController {
    fn default() -> Self {
        glib::Object::new()
    }
}

/// A message that is shown, to which buttons can be added
pub struct Message {
    buttons: gtk::Box,
}

impl Message {
    /// Add a button.  What it does usually includes hiding the message.
    pub fn add_button(&self, label: &str, f: impl Fn() + 'static) {
        let button = gtk::Button::with_mnemonic(label);
        button.connect_clicked(move |_| {
            guard(&f);
        });
        self.buttons.append(&button);
    }
}

fn label(markup: &str, wrap_mode: pango::WrapMode) -> gtk::Label {
    let label = gtk::Label::new(None);
    label.set_markup(markup);
    label.set_wrap(true);
    label.set_wrap_mode(wrap_mode);
    label.set_xalign(0.0);
    label.set_selectable(true);
    // The focus stays in the text when a message appears.
    label.set_focus_on_click(false);
    label
}

impl MsgAreaController {
    pub fn has_message(&self) -> bool {
        self.first_child().is_some()
    }

    pub fn msg_id(&self) -> Option<u32> {
        self.imp().msg_id.get()
    }

    pub fn set_msg_id(&self, id: u32) {
        self.imp().msg_id.set(Some(id));
    }

    pub fn clear(&self) {
        while let Some(child) = self.first_child() {
            self.remove(&child);
        }
        self.imp().msg_id.set(None);
    }

    /// Replace the message.  The texts are markup.  The caller adds buttons.
    pub fn new_from_text_and_icon(
        &self,
        primary: &str,
        secondary: Option<&str>,
        icon_name: Option<&str>,
    ) -> Message {
        self.clear();
        let texts = gtk::Box::new(Orientation::Vertical, 6);
        texts.set_hexpand(true);
        texts.set_valign(gtk::Align::Center);
        texts.append(&label(&format!("<b>{primary}</b>"), pango::WrapMode::WordChar));
        if let Some(secondary) = secondary.filter(|s| !s.is_empty()) {
            let markup = format!("<small>{secondary}</small>");
            texts.append(&label(&markup, pango::WrapMode::WordChar));
        }
        let buttons = gtk::Box::new(Orientation::Vertical, 6);
        buttons.set_valign(gtk::Align::Center);

        let content = gtk::Box::new(Orientation::Horizontal, 12);
        content.add_css_class("meld-message");
        content.set_hexpand(true);
        if let Some(name) = icon_name {
            content.add_css_class("warning");
            let image = gtk::Image::from_icon_name(name);
            image.set_icon_size(gtk::IconSize::Large);
            content.append(&image);
        }
        content.append(&texts);
        content.append(&buttons);
        self.append(&content);
        Message { buttons }
    }

    /// Show a message that can only be hidden, together with those of `close_panes`.
    pub fn add_dismissable_msg(
        &self,
        icon: &str,
        primary: &str,
        secondary: &str,
        close_panes: &[MsgAreaController],
    ) {
        let message = self.new_from_text_and_icon(primary, Some(secondary), Some(icon));
        let own = std::slice::from_ref(self);
        let panes = if close_panes.is_empty() { own } else { close_panes };
        let panes: Vec<_> = panes.iter().map(|p| p.downgrade()).collect();
        message.add_button(&tr("Hi_de"), move || {
            for pane in panes.iter().filter_map(|p| p.upgrade()) {
                pane.clear();
            }
        });
    }

    /// Show a message with a button for an action.
    pub fn add_action_msg(
        &self,
        icon: &str,
        primary: &str,
        secondary: &str,
        action_label: &str,
        callback: impl Fn() + 'static,
    ) {
        let message = self.new_from_text_and_icon(primary, Some(secondary), Some(icon));
        let weak = self.downgrade();
        let clear = move || {
            if let Some(area) = weak.upgrade() {
                area.clear();
            }
        };
        let hide = clear.clone();
        message.add_button(action_label, move || {
            clear();
            callback();
        });
        message.add_button(&tr("Hi_de"), hide);
    }
}
