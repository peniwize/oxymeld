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
use adw::prelude::*;
use adw::subclass::prelude::*;
use glib::Properties;
use gtk::{gio, glib, pango, Orientation};
use oxymeld_core::i18n::tr;
use std::cell::{OnceCell, RefCell};

/// Put the path of a file, or its URI if it has none, on the clipboard.
pub fn copy_path(widget: &impl IsA<gtk::Widget>, file: &gio::File) {
    let path = file.path().map(|p| p.to_string_lossy().into_owned());
    widget.clipboard().set_text(&path.unwrap_or_else(|| file.uri().into()));
}

mod imp {
    use super::*;

    pub struct Widgets {
        icon: gtk::Image,
        label: gtk::Label,
        full_path: gtk::Entry,
        popover: gtk::Popover,
    }

    #[derive(Default, Properties)]
    #[properties(wrapper_type = super::PathLabel)]
    pub struct PathLabel {
        widgets: OnceCell<Widgets>,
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
        #[property(get, set = Self::set_custom_label, nullable)]
        custom_label: RefCell<Option<String>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for PathLabel {
        const NAME: &'static str = "PathLabel";
        type Type = super::PathLabel;
        type ParentType = adw::Bin;
    }

    #[glib::derived_properties]
    impl ObjectImpl for PathLabel {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();

            let actions = gio::SimpleActionGroup::new();
            let add = |name: &str, f: fn(&Self)| {
                let action = gio::SimpleAction::new(name, None);
                let weak = obj.downgrade();
                action.connect_activate(move |_, _| {
                    if let Some(obj) = weak.upgrade() {
                        f(obj.imp());
                    }
                });
                actions.add_action(&action);
            };
            add("copy-full-path", Self::copy_full_path);
            add("open-folder", Self::open_folder);
            obj.insert_action_group("widget", Some(&actions));

            let title = gtk::Label::new(Some(&tr("Path")));
            title.add_css_class("dim-label");
            let full_path = gtk::Entry::builder().editable(false).width_chars(60).build();
            let path = gtk::Box::new(Orientation::Horizontal, 12);
            path.append(&title);
            path.append(&full_path);
            let buttons = gtk::Box::builder()
                .halign(gtk::Align::End)
                .homogeneous(true)
                .css_classes(["linked"])
                .build();
            for (label, tooltip, action) in [
                (tr("Copy Path"), tr("Copy the full path"), "widget.copy-full-path"),
                (
                    tr("Open Containing Folder"),
                    tr("View the folder in file manager"),
                    "widget.open-folder",
                ),
            ] {
                let button = gtk::Button::with_label(&label);
                button.set_tooltip_text(Some(&tooltip));
                button.set_action_name(Some(action));
                buttons.append(&button);
            }
            let content = gtk::Box::new(Orientation::Vertical, 6);
            content.append(&path);
            content.append(&buttons);
            let popover = gtk::Popover::builder().child(&content).build();

            let icon = gtk::Image::builder().visible(false).build();
            // The label must become shorter where there is no room, or long names would widen the
            // window.
            let label = gtk::Label::builder().ellipsize(pango::EllipsizeMode::Middle).build();
            let shown = gtk::Box::new(Orientation::Horizontal, 6);
            shown.append(&icon);
            shown.append(&label);
            let button = gtk::MenuButton::builder()
                .focus_on_click(false)
                .child(&shown)
                .popover(&popover)
                .build();
            obj.set_child(Some(&button));
            let _ = self.widgets.set(Widgets { icon, label, full_path, popover });
            self.update_label();
        }
    }

    impl WidgetImpl for PathLabel {}
    impl BinImpl for PathLabel {}

    impl PathLabel {
        fn set_gfile(&self, file: Option<gio::File>) {
            let parent = self.parent_gfile.borrow().clone();
            self.update_paths(parent, file);
            let path = self.gfile.borrow().as_ref().map(|f| f.parse_name()).unwrap_or_default();
            if let Some(widgets) = self.widgets.get() {
                widgets.full_path.set_text(&path);
            }
        }

        fn set_parent_gfile(&self, parent: Option<gio::File>) {
            let file = self.gfile.borrow().clone();
            self.update_paths(parent, file);
        }

        fn set_icon_name(&self, name: Option<String>) {
            let name = name.filter(|n| !n.is_empty());
            if let Some(Widgets { icon, .. }) = self.widgets.get() {
                icon.set_icon_name(name.as_deref());
                icon.set_visible(name.is_some());
            }
            self.icon_name.replace(name);
        }

        fn set_custom_label(&self, label: Option<String>) {
            self.custom_label.replace(label);
            self.update_label();
        }

        pub fn shown_label(&self) -> String {
            let custom = self.custom_label.borrow().clone().filter(|l| !l.is_empty());
            let label = custom.or_else(|| self.path_label.borrow().clone());
            label.filter(|l| !l.is_empty()).unwrap_or_else(|| tr("Unnamed file"))
        }

        fn update_label(&self) {
            if let Some(widgets) = self.widgets.get() {
                widgets.label.set_text(&self.shown_label());
            }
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
                self.update_label();
            }
        }

        fn copy_full_path(&self) {
            let file = self.gfile.borrow().clone();
            if let Some(file) = file {
                super::copy_path(&*self.obj(), &file);
            }
            self.hide_popover();
        }

        fn open_folder(&self) {
            let file = self.gfile.borrow().clone();
            if let Some(folder) = file.and_then(|f| f.parent()) {
                open_files_external(&[folder], 0);
            }
            self.hide_popover();
        }

        fn hide_popover(&self) {
            if let Some(widgets) = self.widgets.get() {
                widgets.popover.popdown();
            }
        }
    }
}

glib::wrapper! {
    pub struct PathLabel(ObjectSubclass<imp::PathLabel>)
        @extends adw::Bin, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for PathLabel {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl PathLabel {
    /// The text that the user sees.
    pub fn shown_label(&self) -> String {
        self.imp().shown_label()
    }
}
