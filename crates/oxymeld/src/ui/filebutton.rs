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
use crate::ui::gtkutil::accept_files;
use crate::window::is_directory;
use glib::subclass::Signal;
use glib::Properties;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gio, glib, pango};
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
        /// The title of the dialog, if it is not the usual one
        pub title: RefCell<Option<String>>,
        /// Where the dialog starts while there is no file
        pub folder: RefCell<Option<gio::File>>,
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
                let title = obj.imp().title.borrow().clone();
                let title = title.unwrap_or_else(|| {
                    if is_folder {
                        tr("Select Folder")
                    } else {
                        tr("Select File")
                    }
                });
                let initial = obj.file().or_else(|| obj.imp().folder.borrow().clone());
                if let Some(file) = choose(&title, is_folder, initial.as_ref(), &obj).await {
                    obj.select(&file);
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
            ("folder-open-symbolic", tr("Select folder to open in this pane"))
        } else {
            ("document-open-symbolic", tr("Open file in this pane"))
        };
        button.set_icon_name(icon);
        button.set_tooltip_text(Some(&tooltip));
        button
    }

    /// A button that shows the name of the chosen file, and on which files can be dropped.
    pub fn with_name(is_folder: bool, title: &str) -> Self {
        let button: Self = glib::Object::new();
        button.imp().is_folder.set(is_folder);
        button.imp().title.replace(Some(title.to_owned()));
        let icon = if is_folder { "folder-symbolic" } else { "text-x-generic-symbolic" };
        let name = gtk::Label::builder()
            .ellipsize(pango::EllipsizeMode::Middle)
            .hexpand(true)
            .xalign(0.0)
            .build();
        let open = gtk::Image::from_icon_name("document-open-symbolic");
        open.add_css_class("dim-label");
        let content = gtk::Box::builder().spacing(6).build();
        content.append(&gtk::Image::from_icon_name(icon));
        content.append(&name);
        content.append(&open);
        button.set_child(Some(&content));
        let title = title.to_owned();
        let show_name = move |button: &Self| {
            let file = button.file();
            name.set_text(&file.as_ref().map_or_else(|| title.clone(), display_name));
            button.set_tooltip_text(file.map(|f| f.parse_name()).as_deref());
        };
        show_name(&button);
        button.connect_file_notify(show_name);
        let weak = button.downgrade();
        accept_files(&button, move |files| {
            let Some(button) = weak.upgrade() else { return };
            let file = files.first().filter(|f| is_directory(f) == button.imp().is_folder.get());
            if let Some(file) = file {
                button.select(file);
            }
        });
        button
    }

    /// Let the dialog start in this folder as long as no file has been chosen.
    pub fn set_start_folder(&self, folder: &gio::File) {
        self.imp().folder.replace(Some(folder.clone()));
    }

    fn select(&self, file: &gio::File) {
        self.set_file(Some(file));
        self.emit_by_name::<()>("file-selected", &[file]);
    }

    pub fn connect_file_selected(&self, f: impl Fn(&gio::File) + 'static) {
        self.connect_local("file-selected", false, move |args| {
            let file = args[1].get::<gio::File>().ok()?;
            crate::misc::guard(|| f(&file));
            None
        });
    }
}

fn display_name(file: &gio::File) -> String {
    let name = file.basename().unwrap_or_default();
    glib::filename_display_name(name).into()
}
