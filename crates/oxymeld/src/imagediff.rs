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
use crate::melddoc::{
    CloseFuture, CloseResult, ComparisonState, DocBase, DocImpl, MeldDoc, MeldDocExt,
};
use crate::menuhelpers::menu;
use crate::misc::guard;
use crate::ui::gtkutil::popup_menu;
use crate::ui::pathlabel::copy_path;
use adw::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, gdk_pixbuf, gio, glib};
use oxymeld_core::i18n::tr;
use oxymeld_core::misc::shorten_names;
use std::cell::{Cell, RefCell};

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct ImageDiff {
        /// What can have the focus in each pane; contains the image
        pub panes: RefCell<Vec<gtk::Overlay>>,
        pub base: DocBase,
        pub files: RefCell<Vec<Option<gio::File>>>,
        /// The pane that had the focus last
        focus_pane: Cell<Option<usize>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ImageDiff {
        const NAME: &'static str = "ImageDiff";
        type Type = super::ImageDiff;
        type ParentType = gtk::Box;
        type Interfaces = (MeldDoc,);
    }

    impl ObjectImpl for ImageDiff {
        fn constructed(&self) {
            self.parent_constructed();
            self.obj().set_homogeneous(true);
            self.obj().set_spacing(6);
            self.add_action("copy-full-path", copy_path);
            self.add_action("open-external", |_, file| {
                open_files_external(std::slice::from_ref(file), 0);
            });
            self.add_action("open-folder", |_, file| {
                if let Some(parent) = file.parent() {
                    open_files_external(&[parent], 0);
                }
            });
            self.update_actions();
        }
    }

    impl WidgetImpl for ImageDiff {}
    impl BoxImpl for ImageDiff {}

    impl DocImpl for ImageDiff {
        fn base(&self) -> Option<&DocBase> {
            Some(&self.base)
        }

        fn focus_pane(&self) -> Option<gtk::Widget> {
            let pane = self.focus_pane.get()?;
            self.panes.borrow().get(pane).map(|p| p.clone().upcast())
        }

        fn on_delete_event(&self) -> CloseFuture {
            let obj = self.obj().clone();
            Box::pin(async move {
                obj.set_state(ComparisonState::Closing);
                obj.emit_closed(0);
                CloseResult::Closed
            })
        }
    }

    impl ImageDiff {
        /// Add an action for the file in the pane that has the focus.
        fn add_action(&self, name: &str, f: fn(&super::ImageDiff, &gio::File)) {
            let action = gio::SimpleAction::new(name, None);
            let weak = self.obj().downgrade();
            action.connect_activate(move |_, _| {
                let Some(obj) = weak.upgrade() else { return };
                if let Some(file) = obj.imp().focused_file() {
                    guard(|| f(&obj, &file));
                }
            });
            self.base.view_action_group.add_action(&action);
        }

        fn focused_file(&self) -> Option<gio::File> {
            self.files.borrow().get(self.focus_pane.get()?)?.clone()
        }

        fn update_actions(&self) {
            let has_file = self.focused_file().is_some();
            for action in ["copy-full-path", "open-external", "open-folder"] {
                self.base.set_action_enabled(action, has_file);
            }
        }

        fn show_popup_menu(pane: &gtk::Overlay, place: (f64, f64)) {
            let model = menu(&[
                (tr("Open Containing Folder"), "view.open-folder"),
                (tr("Copy Full Path"), "view.copy-full-path"),
            ]);
            popup_menu(pane, &model, place);
        }

        fn create_pane(&self, index: usize) -> gtk::Overlay {
            // Unlike most widgets with a child, an overlay can have the focus itself.
            let pane = gtk::Overlay::builder().focusable(true).css_classes(["meld-image"]).build();
            let focus = gtk::EventControllerFocus::new();
            let weak = self.obj().downgrade();
            focus.connect_enter(move |_| {
                if let Some(obj) = weak.upgrade() {
                    obj.imp().focus_pane.set(Some(index));
                    obj.imp().update_actions();
                }
            });
            pane.add_controller(focus);

            // 0 for all buttons
            let click = gtk::GestureClick::builder().button(0).build();
            click.connect_pressed(move |click, _, x, y| {
                let pane = click.widget().and_downcast::<gtk::Overlay>();
                let Some(pane) = pane else { return };
                pane.grab_focus();
                if click.current_event().is_some_and(|e| e.triggers_context_menu()) {
                    click.set_state(gtk::EventSequenceState::Claimed);
                    guard(|| Self::show_popup_menu(&pane, (x, y)));
                }
            });
            pane.add_controller(click);

            let keys = gtk::EventControllerKey::new();
            keys.connect_key_pressed(move |keys, key, _, modifiers| {
                let is_shift = modifiers.contains(gdk::ModifierType::SHIFT_MASK);
                let is_menu = key == gdk::Key::Menu || key == gdk::Key::F10 && is_shift;
                let pane = keys.widget().and_downcast::<gtk::Overlay>();
                let (Some(pane), true) = (pane, is_menu) else {
                    return glib::Propagation::Proceed;
                };
                guard(|| Self::show_popup_menu(&pane, (6.0, 6.0)));
                glib::Propagation::Stop
            });
            pane.add_controller(keys);
            pane
        }

        pub fn set_num_panes(&self, n: usize) {
            for index in 0..n {
                let pane = self.create_pane(index);
                pane.set_child(Some(&no_image()));
                self.obj().append(&gtk::ScrolledWindow::builder().child(&pane).build());
                self.panes.borrow_mut().push(pane);
            }
            self.base.num_panes.set(n);
        }

        pub fn load(&self, pane: usize, file: &gio::File) {
            let image = match gdk::Texture::from_file(file) {
                Ok(texture) => gtk::Picture::builder()
                    .paintable(&texture)
                    .content_fit(gtk::ContentFit::ScaleDown)
                    .can_shrink(false)
                    .build()
                    .upcast(),
                Err(error) => {
                    glib::g_warning!("oxymeld", "Cannot show {}: {error}", file.parse_name());
                    no_image()
                }
            };
            self.panes.borrow()[pane].set_child(Some(&image));
        }

        pub fn set_files(&self, files: &[Option<gio::File>]) {
            self.files.replace(files.to_vec());
            self.update_actions();
        }
    }
}

glib::wrapper! {
    /// Two or three way comparison of image files
    pub struct ImageDiff(ObjectSubclass<imp::ImageDiff>)
        @extends gtk::Box, gtk::Widget,
        @implements MeldDoc, gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget,
            gtk::Orientable;
}

/// Shown in place of an image that is missing or cannot be read
fn no_image() -> gtk::Widget {
    let image = gtk::Image::from_icon_name("image-missing-symbolic");
    image.set_pixel_size(48);
    image.add_css_class("dim-label");
    image.upcast()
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
        imp.set_files(files);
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
    // Windows and macOS have other names for types.  That of Windows is the extension of the file,
    // and it does not know the MIME types of all.
    let mime_type = gio::content_type_get_mime_type(&content_type);
    let extension = content_type.strip_prefix('.').map(str::to_lowercase);
    gdk_pixbuf::Pixbuf::formats().iter().any(|format| {
        mime_type.as_ref().is_some_and(|t| format.mime_types().contains(t))
            || extension.as_ref().is_some_and(|e| format.extensions().iter().any(|f| f == e))
    })
}

/// Whether all files are images that can be shown.  If there are none, compare texts.
pub fn files_are_images(files: &[Option<gio::File>]) -> bool {
    files.iter().any(Option::is_some) && files.iter().flatten().all(is_image)
}
