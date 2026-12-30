// SPDX-FileCopyrightText: The Meld authors
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/ui/filebutton.py` of Meld 3.24.1.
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

//! The button to choose another file for a pane; a port of `meld/ui/filebutton.py`.

use crate::iohelpers::choose;
use crate::misc::spawn;
use glib::subclass::Signal;
use glib::Properties;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gio, glib};
use oxymeld_core::i18n::tr;
use std::cell::{Cell, RefCell};
use std::sync::OnceLock;

mod imp {
    use super::*;

    #[derive(Default, Properties)]
    #[properties(wrapper_type = super::MeldFileButton)]
    pub struct MeldFileButton {
        /// The file chosen last
        #[property(get, set, nullable)]
        file: RefCell<Option<gio::File>>,
        /// Whether to choose a folder
        pub is_folder: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MeldFileButton {
        const NAME: &'static str = "MeldFileButton";
        type Type = super::MeldFileButton;
        type ParentType = gtk::Button;
    }

    #[glib::derived_properties]
    impl ObjectImpl for MeldFileButton {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                let signal = Signal::builder("file-selected").run_first();
                vec![signal.param_types([gio::File::static_type()]).build()]
            })
        }
    }

    impl WidgetImpl for MeldFileButton {}

    impl ButtonImpl for MeldFileButton {
        fn clicked(&self) {
            let obj = self.obj().clone();
            spawn(async move {
                let is_folder = obj.imp().is_folder.get();
                let title = if is_folder { tr("Select Folder") } else { tr("Select File") };
                if let Some(file) = choose(&title, is_folder, obj.file().as_ref(), &obj).await {
                    obj.set_file(Some(&file));
                    obj.emit_by_name::<()>("file-selected", &[&file]);
                }
            });
        }
    }
}

glib::wrapper! {
    pub struct MeldFileButton(ObjectSubclass<imp::MeldFileButton>)
        @extends gtk::Button, gtk::Widget,
        @implements gtk::Accessible, gtk::Actionable, gtk::Buildable, gtk::ConstraintTarget;
}

impl MeldFileButton {
    pub fn new(is_folder: bool) -> Self {
        let button: Self = glib::Object::new();
        button.imp().is_folder.set(is_folder);
        let (icon, tooltip) = if is_folder {
            ("folder-open-symbolic", tr("Open folder in this pane"))
        } else {
            ("document-open-symbolic", tr("Open file in this pane"))
        };
        button.set_icon_name(icon);
        button.set_tooltip_text(Some(&tooltip));
        button
    }

    pub fn connect_file_selected(&self, f: impl Fn(&gio::File) + 'static) {
        self.connect_local("file-selected", false, move |args| {
            let file = args[1].get::<gio::File>().ok()?;
            crate::misc::guard(|| f(&file));
            None
        });
    }
}
