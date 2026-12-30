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

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{glib, pango, Orientation, ResponseType};
use oxymeld_core::i18n::tr;
use std::cell::{Cell, RefCell};

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct MsgAreaController {
        pub msgarea: RefCell<Option<gtk::InfoBar>>,
        pub msg_id: Cell<Option<u32>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MsgAreaController {
        const NAME: &'static str = "MsgAreaController";
        type Type = super::MsgAreaController;
        type ParentType = gtk::Box;

        fn class_init(class: &mut Self::Class) {
            crate::subclass::keep_style_path::<Self>(class);
        }
    }

    impl ObjectImpl for MsgAreaController {}
    impl WidgetImpl for MsgAreaController {}
    impl ContainerImpl for MsgAreaController {}
    impl BoxImpl for MsgAreaController {}
}

glib::wrapper! {
    pub struct MsgAreaController(ObjectSubclass<imp::MsgAreaController>)
        @extends gtk::Box, gtk::Container, gtk::Widget,
        @implements gtk::Buildable, gtk::Orientable;
}

fn label(markup: &str, wrap_mode: pango::WrapMode) -> gtk::Label {
    let label = gtk::Label::new(None);
    label.set_markup(markup);
    label.set_line_wrap(true);
    label.set_line_wrap_mode(wrap_mode);
    label.set_xalign(0.0);
    label.set_can_focus(true);
    label.set_selectable(true);
    label
}

/// The texts are markup.
pub fn layout_text_and_icon(
    primary: &str,
    secondary: Option<&str>,
    icon_name: Option<&str>,
) -> gtk::Box {
    let content = gtk::Box::new(Orientation::Horizontal, 8);
    if let Some(name) = icon_name {
        let image = gtk::Image::from_icon_name(Some(name), gtk::IconSize::Dialog);
        content.pack_start(&image, false, false, 0);
    }
    let texts = gtk::Box::new(Orientation::Vertical, 6);
    let primary = label(&format!("<b>{primary}</b>"), pango::WrapMode::WordChar);
    texts.pack_start(&primary, true, true, 0);
    if let Some(secondary) = secondary.filter(|s| !s.is_empty()) {
        let secondary = label(&format!("<small>{secondary}</small>"), pango::WrapMode::Word);
        texts.pack_start(&secondary, true, true, 0);
    }
    content.pack_start(&texts, true, true, 0);
    content.show_all();
    content
}

impl MsgAreaController {
    pub fn has_message(&self) -> bool {
        self.imp().msgarea.borrow().is_some()
    }

    pub fn msg_id(&self) -> Option<u32> {
        self.imp().msg_id.get()
    }

    pub fn set_msg_id(&self, id: u32) {
        self.imp().msg_id.set(Some(id));
    }

    pub fn clear(&self) {
        let old = self.imp().msgarea.take();
        if let Some(old) = old {
            self.remove(&old);
            // Nobody uses a message that has been removed.
            unsafe { old.destroy() };
        }
        self.imp().msg_id.set(None);
    }

    /// Replace the message.  The texts are markup.  The caller adds buttons and shows it.
    pub fn new_from_text_and_icon(
        &self,
        primary: &str,
        secondary: Option<&str>,
        icon_name: Option<&str>,
    ) -> gtk::InfoBar {
        self.clear();
        let msgarea = gtk::InfoBar::new();
        self.imp().msgarea.replace(Some(msgarea.clone()));

        let content_area = msgarea.content_area();
        content_area.foreach(|child| content_area.remove(child));
        content_area.add(&layout_text_and_icon(primary, secondary, icon_name));
        if let Some(area) = msgarea.action_area() {
            area.set_orientation(Orientation::Vertical);
        }
        self.pack_start(&msgarea, true, true, 0);
        msgarea
    }

    /// Show a message that can only be hidden, together with those of `close_panes`.
    pub fn add_dismissable_msg(
        &self,
        icon: &str,
        primary: &str,
        secondary: &str,
        close_panes: &[MsgAreaController],
    ) -> gtk::InfoBar {
        let msgarea = self.new_from_text_and_icon(primary, Some(secondary), Some(icon));
        msgarea.add_button(&tr("Hi_de"), ResponseType::Close);
        let own = std::slice::from_ref(self);
        let panes = if close_panes.is_empty() { own } else { close_panes };
        let panes: Vec<_> = panes.iter().map(|p| p.downgrade()).collect();
        msgarea.connect_response(move |_, _| {
            for pane in panes.iter().filter_map(|p| p.upgrade()) {
                pane.clear();
            }
        });
        msgarea.show_all();
        msgarea
    }

    /// Show a message with a button for an action.
    pub fn add_action_msg(
        &self,
        icon: &str,
        primary: &str,
        secondary: &str,
        action_label: &str,
        callback: impl Fn() + 'static,
    ) -> gtk::InfoBar {
        let msgarea = self.new_from_text_and_icon(primary, Some(secondary), Some(icon));
        msgarea.add_button(action_label, ResponseType::Accept);
        msgarea.add_button(&tr("Hi_de"), ResponseType::Close);
        msgarea.connect_response(glib::clone!(@weak self as this => move |_, response| {
            this.clear();
            if response == ResponseType::Accept {
                callback();
            }
        }));
        msgarea.show_all();
        msgarea
    }
}
