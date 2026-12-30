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

use glib::subclass::Signal;
use glib::Properties;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gio, glib, FileChooserAction};
use std::cell::{Cell, RefCell};
use std::sync::OnceLock;

mod imp {
    use super::*;

    #[derive(Properties)]
    #[properties(wrapper_type = super::MeldFileButton)]
    pub struct MeldFileButton {
        /// The file chosen last
        #[property(get, set, nullable)]
        file: RefCell<Option<gio::File>>,
        #[property(get, construct_only)]
        pane: Cell<i32>,
        #[property(name = "action", get, construct_only, builder(FileChooserAction::Open))]
        chooser_action: Cell<FileChooserAction>,
        #[property(get, construct_only, default = true)]
        local_only: Cell<bool>,
        #[property(get, construct_only)]
        dialog_label: RefCell<String>,
    }

    impl Default for MeldFileButton {
        fn default() -> Self {
            MeldFileButton {
                file: RefCell::default(),
                pane: Cell::default(),
                chooser_action: Cell::new(FileChooserAction::Open),
                local_only: Cell::new(true),
                dialog_label: RefCell::default(),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MeldFileButton {
        const NAME: &'static str = "MeldFileButton";
        type Type = super::MeldFileButton;
        type ParentType = gtk::Button;

        fn class_init(class: &mut Self::Class) {
            crate::subclass::keep_style_path::<Self>(class);
        }
    }

    #[glib::derived_properties]
    impl ObjectImpl for MeldFileButton {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![Signal::builder("file-selected")
                    .run_first()
                    .param_types([i32::static_type(), gio::File::static_type()])
                    .build()]
            })
        }
    }

    impl WidgetImpl for MeldFileButton {
        fn realize(&self) {
            self.parent_realize();
            let icon = match self.chooser_action.get() {
                FileChooserAction::SelectFolder => "folder-open-symbolic",
                _ => "document-open-symbolic",
            };
            let image = gtk::Image::from_icon_name(Some(icon), gtk::IconSize::Button);
            self.obj().set_image(Some(&image));
        }
    }

    impl ContainerImpl for MeldFileButton {}
    impl BinImpl for MeldFileButton {}

    impl ButtonImpl for MeldFileButton {
        fn clicked(&self) {
            let obj = self.obj();
            let dialog = gtk::FileChooserNative::new(
                Some(&self.dialog_label.borrow()),
                obj.toplevel().and_downcast_ref::<gtk::Window>(),
                self.chooser_action.get(),
                None,
                None,
            );
            dialog.set_local_only(self.local_only.get());
            if let Some(file) = obj.file().filter(|f| f.path().is_some()) {
                // An error means that the dialog starts elsewhere.
                let _ = dialog.set_file(&file);
            }
            let response = dialog.run();
            let file = dialog.file();
            dialog.destroy();
            let Some(file) = file.filter(|_| response == gtk::ResponseType::Accept) else {
                return;
            };
            obj.set_file(Some(&file));
            obj.emit_by_name::<()>("file-selected", &[&self.pane.get(), &file]);
        }
    }
}

glib::wrapper! {
    pub struct MeldFileButton(ObjectSubclass<imp::MeldFileButton>)
        @extends gtk::Button, gtk::Bin, gtk::Container, gtk::Widget,
        @implements gtk::Actionable, gtk::Buildable;
}
