// SPDX-FileCopyrightText: 2019-2021 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/ui/pathlabel.py` of Meld 3.24.1.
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

//! The button that shows a file's name; a port of `meld/ui/pathlabel.py`.

use crate::externalhelpers::open_files_external;
use crate::iohelpers::{format_home_relative_path, format_parent_relative_path};
use glib::Properties;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, gio, glib, pango, CompositeTemplate};
use oxymeld_core::i18n::tr;
use std::cell::RefCell;

/// Put the path of a file, or its URI if it has none, on the clipboard.
pub fn copy_path(file: &gio::File) {
    let path = file.path().map(|p| p.to_string_lossy().into_owned());
    let clipboard = gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD);
    clipboard.set_text(&path.unwrap_or_else(|| file.uri().into()));
    clipboard.store();
}

mod imp {
    use super::*;

    #[derive(Default, CompositeTemplate, Properties)]
    #[properties(wrapper_type = super::PathLabel)]
    #[template(resource = "/io/github/peniwize/Oxymeld/ui/path-label.ui")]
    pub struct PathLabel {
        #[template_child]
        full_path_label: TemplateChild<gtk::Entry>,
        #[property(get, set = Self::set_gfile, nullable)]
        gfile: RefCell<Option<gio::File>>,
        /// The folder with which the displayed path starts
        #[property(get, set = Self::set_parent_gfile, nullable)]
        parent_gfile: RefCell<Option<gio::File>>,
        #[property(get, nullable)]
        path_label: RefCell<Option<String>>,
        #[property(get, set = Self::set_icon_name, nullable)]
        icon_name: RefCell<Option<String>>,
        /// Shown in place of the path
        #[property(get, set, nullable)]
        custom_label: RefCell<Option<String>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for PathLabel {
        const NAME: &'static str = "PathLabel";
        type Type = super::PathLabel;
        type ParentType = gtk::MenuButton;

        fn class_init(class: &mut Self::Class) {
            crate::subclass::keep_style_path::<Self>(class);
            Self::bind_template(class);
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    #[glib::derived_properties]
    impl ObjectImpl for PathLabel {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.drag_dest_set(gtk::DestDefaults::ALL, &[], gdk::DragAction::COPY);
            obj.drag_dest_add_uri_targets();

            // A template can have set another text, which stays until there is a file.
            if ButtonExt::label(&*obj).is_none() {
                self.update_label();
            }
            obj.connect_path_label_notify(|obj| obj.imp().update_label());
            obj.connect_custom_label_notify(|obj| obj.imp().update_label());
            obj.connect_gfile_notify(|obj| {
                let path = obj.gfile().map(|f| f.parse_name()).unwrap_or_default();
                obj.imp().full_path_label.set_text(&path);
            });

            let actions = gio::SimpleActionGroup::new();
            let add = |name: &str, f: fn(&Self)| {
                let action = gio::SimpleAction::new(name, None);
                action.connect_activate(glib::clone!(@weak obj => move |_, _| f(obj.imp())));
                actions.add_action(&action);
            };
            add("copy-full-path", Self::copy_full_path);
            add("open-folder", Self::open_folder);
            obj.insert_action_group("widget", Some(&actions));

            // The label must become shorter where there is no room, or long names would widen the
            // window.  GtkButton makes a new GtkLabel whenever its text changes.
            ButtonExt::connect_label_notify(&*obj, |obj| {
                for label in obj.children().iter().filter_map(|c| c.downcast_ref::<gtk::Label>()) {
                    label.set_ellipsize(pango::EllipsizeMode::Middle);
                }
            });
        }
    }

    impl WidgetImpl for PathLabel {}
    impl ContainerImpl for PathLabel {}
    impl BinImpl for PathLabel {}
    impl ButtonImpl for PathLabel {}
    impl ToggleButtonImpl for PathLabel {}
    impl MenuButtonImpl for PathLabel {}

    impl PathLabel {
        fn set_gfile(&self, file: Option<gio::File>) {
            let parent = self.parent_gfile.borrow().clone();
            self.update_paths(parent, file);
        }

        fn set_parent_gfile(&self, parent: Option<gio::File>) {
            let file = self.gfile.borrow().clone();
            self.update_paths(parent, file);
        }

        fn set_icon_name(&self, name: Option<String>) {
            let name = name.filter(|n| !n.is_empty());
            let image = name
                .as_deref()
                .map(|name| gtk::Image::from_icon_name(Some(name), gtk::IconSize::Button));
            self.obj().set_image(image.as_ref());
            self.obj().set_always_show_image(image.is_some());
            self.icon_name.replace(name);
        }

        fn update_label(&self) {
            let custom = self.custom_label.borrow().clone().filter(|l| !l.is_empty());
            let label = custom.or_else(|| self.path_label.borrow().clone());
            let label = label.filter(|l| !l.is_empty()).unwrap_or_else(|| tr("Unnamed file"));
            ButtonExt::set_label(&*self.obj(), &label);
        }

        fn update_paths(&self, parent: Option<gio::File>, file: Option<gio::File>) {
            let label = match (&parent, &file) {
                (Some(parent), Some(file)) => {
                    let folder = file.parent();
                    let is_inside = folder.is_some_and(|folder| {
                        parent.equal(&folder) || parent.relative_path(&folder).is_some()
                    });
                    match format_parent_relative_path(parent, file) {
                        Ok(label) if is_inside => Some(label),
                        _ => {
                            let (file, parent) = (file.parse_name(), parent.parse_name());
                            glib::g_warning!("oxymeld", "Path {file} is not inside {parent}");
                            return;
                        }
                    }
                }
                // Without a parent yet, the name of the file is better than nothing.
                (None, Some(file)) => Some(format_home_relative_path(file)),
                _ => None,
            };
            self.parent_gfile.replace(parent);
            self.gfile.replace(file);
            if label.is_some() {
                self.path_label.replace(label);
                self.obj().notify_path_label();
            }
        }

        fn copy_full_path(&self) {
            let file = self.gfile.borrow().clone();
            if let Some(file) = file {
                super::copy_path(&file);
            }
        }

        fn open_folder(&self) {
            let file = self.gfile.borrow().clone();
            if let Some(folder) = file.and_then(|f| f.parent()) {
                open_files_external(&[folder], 0);
            }
        }
    }
}

glib::wrapper! {
    pub struct PathLabel(ObjectSubclass<imp::PathLabel>)
        @extends gtk::MenuButton, gtk::ToggleButton, gtk::Button, gtk::Bin, gtk::Container,
            gtk::Widget,
        @implements gtk::Actionable, gtk::Buildable;
}
