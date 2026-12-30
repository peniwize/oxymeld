// SPDX-FileCopyrightText: 2002-2009 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2008-2009, 2013, 2019 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/ui/notebooklabel.py` of Meld 3.24.1.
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

//! The label of a tab, with a button to close it; a port of `meld/ui/notebooklabel.py`.

use crate::template::{self, TemplateCallbacks};
use glib::subclass::InitializingObject;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, CompositeTemplate};
use std::cell::RefCell;
use std::rc::Rc;

mod imp {
    use super::*;

    #[derive(Default, CompositeTemplate, glib::Properties)]
    #[properties(wrapper_type = super::NotebookLabel)]
    #[template(resource = "/io/github/peniwize/Oxymeld/ui/notebook-label.ui")]
    pub struct NotebookLabel {
        #[template_child]
        pub label: TemplateChild<gtk::Label>,
        #[property(get, set, name = "label-text")]
        pub label_text: RefCell<String>,
        /// Asks the page to close; the counterpart of the `page` property in Python.
        pub close: RefCell<Option<Rc<dyn Fn()>>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for NotebookLabel {
        const NAME: &'static str = "NotebookLabel";
        type Type = super::NotebookLabel;
        type ParentType = gtk::EventBox;

        fn class_init(class: &mut Self::Class) {
            crate::subclass::keep_style_path::<Self>(class);
            template::bind::<Self>(class);
        }

        fn instance_init(obj: &InitializingObject<Self>) {
            obj.init_template();
        }
    }

    #[glib::derived_properties]
    impl ObjectImpl for NotebookLabel {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.bind_property("label-text", &*self.label, "label").sync_create().build();
            obj.bind_property("label-text", &*obj, "tooltip-text").sync_create().build();
        }
    }

    impl WidgetImpl for NotebookLabel {}
    impl ContainerImpl for NotebookLabel {}
    impl BinImpl for NotebookLabel {}
    impl EventBoxImpl for NotebookLabel {}

    impl TemplateCallbacks for NotebookLabel {
        fn callback(&self, handler: &str, args: &[glib::Value]) -> Option<glib::Value> {
            let close = match handler {
                "on_close_button_clicked" => true,
                // Middle-click on the tab closes the tab.
                "on_label_button_press_event" => {
                    let event = args[1].get::<gdk::Event>().ok()?;
                    event.event_type() == gdk::EventType::ButtonPress && event.button() == Some(2)
                }
                _ => unreachable!("handler {handler}"),
            };
            let page = self.close.borrow().clone();
            if let Some(page) = page.filter(|_| close) {
                page();
            }
            None
        }
    }
}

glib::wrapper! {
    pub struct NotebookLabel(ObjectSubclass<imp::NotebookLabel>)
        @extends gtk::EventBox, gtk::Bin, gtk::Container, gtk::Widget,
        @implements gtk::Buildable;
}

impl NotebookLabel {
    /// `close` is called when the user wants to close the page.
    pub fn new(text: &str, close: impl Fn() + 'static) -> Self {
        let label: Self = glib::Object::builder().property("label-text", text).build();
        *label.imp().close.borrow_mut() = Some(Rc::new(close));
        label
    }
}
