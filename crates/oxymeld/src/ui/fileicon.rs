// SPDX-FileCopyrightText: 2002-2006 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2010, 2012-2013 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/ui/emblemcellrenderer.py` of Meld 3.24.1.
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

//! The icon of a file with a colour and a small emblem; a port of `meld/ui/emblemcellrenderer.py`.

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene};
use std::cell::{Cell, RefCell};

const ICON_SIZE: i32 = 16;
const EMBLEM_SIZE: i32 = 8;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct FileIcon {
        pub icon_name: Cell<Option<&'static str>>,
        /// Shown on top of the icon
        pub emblem_name: Cell<Option<&'static str>>,
        pub tint: Cell<Option<gdk::RGBA>>,
        /// The pictures, found when they are drawn for the first time
        pictures: RefCell<Option<[Option<gtk::IconPaintable>; 2]>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for FileIcon {
        const NAME: &'static str = "MeldFileIcon";
        type Type = super::FileIcon;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("file-icon");
            class.set_accessible_role(gtk::AccessibleRole::Presentation);
        }
    }

    impl ObjectImpl for FileIcon {}

    impl WidgetImpl for FileIcon {
        fn measure(&self, _: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
            (ICON_SIZE, ICON_SIZE, -1, -1)
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let mut pictures = self.pictures.borrow_mut();
            let [icon, emblem] = pictures.get_or_insert_with(|| {
                let load = |name: Option<&str>, size| name.map(|name| self.load(name, size));
                [load(self.icon_name.get(), ICON_SIZE), load(self.emblem_name.get(), EMBLEM_SIZE)]
            });
            let Some(icon) = icon else { return };
            let y = (self.obj().height() - ICON_SIZE) / 2;
            snapshot.translate(&graphene::Point::new(0.0, y as f32));
            if let Some(tint) = self.tint.get() {
                push_tint(snapshot, tint);
            }
            self.draw(snapshot, icon, ICON_SIZE);
            if self.tint.get().is_some() {
                snapshot.pop();
            }
            if let Some(emblem) = emblem {
                let x = (ICON_SIZE - EMBLEM_SIZE) as f32;
                snapshot.translate(&graphene::Point::new(x, 0.0));
                self.draw(snapshot, emblem, EMBLEM_SIZE);
            }
        }

        fn system_setting_changed(&self, settings: &gtk::SystemSetting) {
            self.parent_system_setting_changed(settings);
            self.redraw();
        }
    }

    impl FileIcon {
        pub fn redraw(&self) {
            self.pictures.take();
            self.obj().queue_draw();
        }

        fn load(&self, name: &str, size: i32) -> gtk::IconPaintable {
            let obj = self.obj();
            let theme = gtk::IconTheme::for_display(&obj.display());
            let flags = gtk::IconLookupFlags::empty();
            theme.lookup_icon(name, &[], size, obj.scale_factor(), obj.direction(), flags)
        }

        fn draw(&self, snapshot: &gtk::Snapshot, icon: &gtk::IconPaintable, size: i32) {
            use gtk::prelude::SymbolicPaintableExt as _;
            let size = f64::from(size);
            // Only symbolic icons get the colour of the text.
            icon.snapshot_symbolic(snapshot, size, size, &[self.obj().color()]);
        }
    }

    /// Give a colour to what is drawn until the next `pop`.
    fn push_tint(snapshot: &gtk::Snapshot, tint: gdk::RGBA) {
        const STRENGTH: f32 = 0.4;
        let (r, g, b) = (tint.red(), tint.green(), tint.blue());
        // Adjust the colour by its difference from a brightness that has been found to be
        // satisfying
        let luma = (r + r + b + g + g + g) / 6.0;
        let extra = (1.2 - luma) / 3.0;
        let [r, g, b] = [r, g, b].map(|x| (x + extra).min(1.0) * STRENGTH);
        let rest = 1.0 - STRENGTH;
        let scale = graphene::Matrix::from_float([
            rest, 0.0, 0.0, 0.0, 0.0, rest, 0.0, 0.0, 0.0, 0.0, rest, 0.0, 0.0, 0.0, 0.0, 1.0,
        ]);
        snapshot.push_color_matrix(&scale, &graphene::Vec4::new(r, g, b, 0.0));
    }
}

glib::wrapper! {
    pub struct FileIcon(ObjectSubclass<imp::FileIcon>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for FileIcon {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl FileIcon {
    pub fn set(
        &self,
        icon: Option<&'static str>,
        tint: Option<gdk::RGBA>,
        emblem: Option<&'static str>,
    ) {
        let imp = self.imp();
        let old = (imp.icon_name.replace(icon), imp.tint.replace(tint));
        if (old, imp.emblem_name.replace(emblem)) != ((icon, tint), emblem) {
            imp.redraw();
        }
    }
}
