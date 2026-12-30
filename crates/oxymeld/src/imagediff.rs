// SPDX-FileCopyrightText: 2002-2006 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2009-2019 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2023 Martin van Zijl <martin.vanzijl@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/imagediff.py` of Meld 3.24.1.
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

//! The comparison of images; a port of `meld/imagediff.py`.

use crate::externalhelpers::open_files_external;
use crate::melddoc::{ComparisonState, DocBase, DocImpl, MeldDoc, MeldDocExt};
use crate::template::{self, guard, TemplateCallbacks};
use crate::ui::gtkutil::attach_menu;
use glib::subclass::InitializingObject;
use gtk::gio::prelude::FileExt as _;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, gdk_pixbuf, gio, glib, CompositeTemplate};
use oxymeld_core::i18n::tr;
use oxymeld_core::misc::shorten_names;
use std::cell::{OnceCell, RefCell};

mod imp {
    use super::*;

    #[derive(Default, CompositeTemplate)]
    #[template(resource = "/io/github/peniwize/Oxymeld/ui/imagediff.ui")]
    pub struct ImageDiff {
        #[template_child]
        scroll_window0: TemplateChild<gtk::ScrolledWindow>,
        #[template_child]
        scroll_window1: TemplateChild<gtk::ScrolledWindow>,
        #[template_child]
        scroll_window2: TemplateChild<gtk::ScrolledWindow>,
        #[template_child]
        viewport0: TemplateChild<gtk::Viewport>,
        #[template_child]
        viewport1: TemplateChild<gtk::Viewport>,
        #[template_child]
        viewport2: TemplateChild<gtk::Viewport>,
        #[template_child]
        image_event_box0: TemplateChild<gtk::EventBox>,
        #[template_child]
        image_event_box1: TemplateChild<gtk::EventBox>,
        #[template_child]
        image_event_box2: TemplateChild<gtk::EventBox>,
        #[template_child]
        image_main0: TemplateChild<gtk::Image>,
        #[template_child]
        image_main1: TemplateChild<gtk::Image>,
        #[template_child]
        image_main2: TemplateChild<gtk::Image>,
        pub base: DocBase,
        pub files: RefCell<Vec<Option<gio::File>>>,
        popup_menu: OnceCell<gtk::Menu>,
        toolbar_actions: OnceCell<gtk::Widget>,
        focus_pane: RefCell<Option<gtk::Widget>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ImageDiff {
        const NAME: &'static str = "ImageDiff";
        type Type = super::ImageDiff;
        type ParentType = gtk::Box;
        type Interfaces = (MeldDoc,);

        fn class_init(class: &mut Self::Class) {
            crate::subclass::keep_style_path::<Self>(class);
            template::bind::<Self>(class);
        }

        fn instance_init(obj: &InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for ImageDiff {
        fn constructed(&self) {
            self.parent_constructed();
            self.add_action("copy-full-path", |file| {
                let clipboard = gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD);
                // The clipboard is for text, so use the URI if the path is not valid UTF-8, which
                // is an error in the original.
                let path = file.path().and_then(|p| p.to_str().map(String::from));
                clipboard.set_text(&path.unwrap_or_else(|| file.uri().into()));
                clipboard.store();
            });
            self.add_action("open-external", |file| {
                open_files_external(std::slice::from_ref(file), 0)
            });
            self.add_action("open-folder", |file| {
                if let Some(parent) = file.parent() {
                    open_files_external(&[parent], 0);
                }
            });

            let builder =
                gtk::Builder::from_resource("/io/github/peniwize/Oxymeld/ui/imagediff-menus.ui");
            if let Some(model) = builder.object::<gio::MenuModel>("imagediff-context-menu") {
                let menu = gtk::Menu::from_model(&model);
                attach_menu(&menu, &*self.obj());
                let _ = self.popup_menu.set(menu);
            }
            let builder =
                gtk::Builder::from_resource("/io/github/peniwize/Oxymeld/ui/imagediff-actions.ui");
            if let Some(toolbar) = builder.object("view-toolbar") {
                let _ = self.toolbar_actions.set(toolbar);
            }
        }
    }

    impl WidgetImpl for ImageDiff {}
    impl ContainerImpl for ImageDiff {}
    impl BoxImpl for ImageDiff {}

    impl TemplateCallbacks for ImageDiff {
        fn callback(&self, handler: &str, args: &[glib::Value]) -> Option<glib::Value> {
            match handler {
                "on_imageview_popup_menu" => {
                    self.popup_menu.get()?.popup_at_pointer(None);
                    return Some(true.to_value());
                }
                "on_imageview_button_press_event" => {
                    let event: gdk::Event = args[1].get().ok()?;
                    if event.button() == Some(3) {
                        args[0].get::<gtk::Widget>().ok()?.grab_focus();
                        self.popup_menu.get()?.popup_at_pointer(Some(&event));
                        return Some(true.to_value());
                    }
                }
                "on_imageview_focus_in_event" => {
                    self.focus_pane.replace(args[0].get().ok());
                    self.update_actions();
                }
                "on_imageview_focus_out_event" => self.update_actions(),
                _ => unreachable!("handler {handler}"),
            }
            None
        }
    }

    impl DocImpl for ImageDiff {
        fn base(&self) -> Option<&DocBase> {
            Some(&self.base)
        }

        fn toolbar_actions(&self) -> Option<gtk::Widget> {
            self.toolbar_actions.get().cloned()
        }

        fn focus_pane(&self) -> Option<gtk::Widget> {
            self.focus_pane.borrow().clone()
        }

        fn on_delete_event(&self) -> gtk::ResponseType {
            let obj = self.obj();
            obj.set_state(ComparisonState::Closing);
            obj.emit_closed(0);
            gtk::ResponseType::Ok
        }
    }

    impl ImageDiff {
        /// Add an action for the file in the pane that has the focus.
        fn add_action(&self, name: &str, f: fn(&gio::File)) {
            let action = gio::SimpleAction::new(name, None);
            let weak = self.obj().downgrade();
            action.connect_activate(move |_, _| {
                let file = weak.upgrade().and_then(|obj| obj.imp().focused_file());
                if let Some(file) = file {
                    guard(|| f(&file));
                }
            });
            self.base.view_action_group.add_action(&action);
        }

        fn event_boxes(&self) -> [&gtk::EventBox; 3] {
            [&self.image_event_box0, &self.image_event_box1, &self.image_event_box2]
        }

        fn images(&self) -> [&gtk::Image; 3] {
            [&self.image_main0, &self.image_main1, &self.image_main2]
        }

        fn focused_file(&self) -> Option<gio::File> {
            let boxes = self.event_boxes();
            let pane = boxes[..self.base.num_panes.get()].iter().position(|b| b.is_focus())?;
            self.files.borrow().get(pane)?.clone()
        }

        fn update_actions(&self) {
            let has_pane = self.focus_pane.borrow().is_some();
            self.base.set_action_enabled("open-external", has_pane);
        }

        pub fn set_num_panes(&self, n: usize) {
            if n == self.base.num_panes.get() || !(1..=3).contains(&n) {
                return;
            }
            let windows = [&self.scroll_window0, &self.scroll_window1, &self.scroll_window2];
            let viewports = [&self.viewport0, &self.viewport1, &self.viewport2];
            for i in 0..3 {
                self.images()[i].set_visible(i < n);
                self.event_boxes()[i].set_visible(i < n);
                windows[i].set_visible(i < n);
                viewports[i].set_visible(i < n);
            }
            self.base.num_panes.set(n);
        }

        pub fn load(&self, pane: usize, file: &gio::File) {
            self.images()[pane].set_from_file(file.path());
        }
    }
}

glib::wrapper! {
    /// Two or three way comparison of image files
    pub struct ImageDiff(ObjectSubclass<imp::ImageDiff>)
        @extends gtk::Box, gtk::Container, gtk::Widget,
        @implements MeldDoc, gtk::Buildable, gtk::Orientable;
}

impl ImageDiff {
    pub fn new(num_panes: usize) -> Self {
        let doc: Self = glib::Object::new();
        doc.imp().set_num_panes(num_panes);
        doc
    }

    /// Show the given files.  A pane without a file is left as it is.
    pub fn set_files(&self, files: &[Option<gio::File>]) {
        let imp = self.imp();
        if files.len() != imp.base.num_panes.get() {
            return;
        }
        for (pane, file) in files.iter().enumerate() {
            if let Some(file) = file {
                imp.load(pane, file);
            }
        }
        imp.files.replace(files.to_vec());
        self.recompute_label();
    }

    fn recompute_label(&self) {
        let names: Vec<String> =
            self.imp().files.borrow().iter().flatten().map(display_path).collect();
        let label = shorten_names(&names).join(" — ");
        let tooltip = format!("{}\n{}", tr("File comparison:"), names.join("\n"));
        self.emit_label_changed(&label, Some(&tooltip));
    }
}

/// The original fails for files without a local path.
fn display_path(file: &gio::File) -> String {
    match file.path() {
        Some(path) => path.to_string_lossy().into_owned(),
        None => file.uri().into(),
    }
}

fn is_image(file: &gio::File) -> bool {
    // The original ignores only some errors.  The others would keep it from opening a
    // comparison; here they are left to the comparison of texts, which shows them.
    let content_type = file
        .query_info("standard::content-type", gio::FileQueryInfoFlags::NONE, gio::Cancellable::NONE)
        .ok()
        .and_then(|info| info.content_type());
    let Some(content_type) = content_type else { return false };
    let formats = gdk_pixbuf::Pixbuf::formats();
    formats.iter().any(|f| f.mime_types().contains(&content_type))
}

/// Whether all files are images that can be shown.  If there are none, compare texts.
pub fn files_are_images(files: &[Option<gio::File>]) -> bool {
    files.iter().any(Option::is_some) && files.iter().flatten().all(is_image)
}
