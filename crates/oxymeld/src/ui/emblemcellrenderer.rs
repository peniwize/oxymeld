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

//! An icon with a colour and a small emblem; a port of `meld/ui/emblemcellrenderer.py`.

use glib::Properties;
use gtk::cairo::{Context, Operator};
use gtk::gdk::{self, gdk_pixbuf::Pixbuf, prelude::GdkContextExt};
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

const ICON_SIZE: i32 = 16;
const EMBLEM_SIZE: i32 = 8;

thread_local! {
    static ICONS: RefCell<HashMap<(String, i32), Option<Pixbuf>>> = RefCell::default();
}

fn load_icon(name: &str, size: i32) -> Option<Pixbuf> {
    let key = (name.to_owned(), size);
    if let Some(icon) = ICONS.with_borrow(|icons| icons.get(&key).cloned()) {
        return icon;
    }
    let theme = gtk::IconTheme::default()?;
    let icon = theme.load_icon(name, size, gtk::IconLookupFlags::empty()).ok().flatten();
    // A copy, so that the icon theme can free its data when it changes.
    let icon = icon.and_then(|icon| icon.copy());
    if icon.is_none() {
        glib::g_info!("oxymeld", "Icon {name} not found; an icon theme is missing");
    }
    ICONS.with_borrow_mut(|icons| icons.insert(key, icon.clone()));
    icon
}

mod imp {
    use super::*;

    #[derive(Properties)]
    #[properties(wrapper_type = super::EmblemCellRenderer)]
    pub struct EmblemCellRenderer {
        #[property(get, set, nullable, default = Some("text-x-generic"))]
        icon_name: RefCell<Option<String>>,
        /// Shown on top of the icon
        #[property(get, set, nullable)]
        emblem_name: RefCell<Option<String>>,
        #[property(get, set, nullable)]
        icon_tint: Cell<Option<gdk::RGBA>>,
    }

    impl Default for EmblemCellRenderer {
        fn default() -> Self {
            EmblemCellRenderer {
                icon_name: RefCell::new(Some("text-x-generic".to_owned())),
                emblem_name: RefCell::default(),
                icon_tint: Cell::default(),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for EmblemCellRenderer {
        const NAME: &'static str = "EmblemCellRenderer";
        type Type = super::EmblemCellRenderer;
        type ParentType = gtk::CellRenderer;
    }

    #[glib::derived_properties]
    impl ObjectImpl for EmblemCellRenderer {}

    impl CellRendererImpl for EmblemCellRenderer {
        fn preferred_width<P: IsA<gtk::Widget>>(&self, _: &P) -> (i32, i32) {
            (ICON_SIZE, ICON_SIZE)
        }

        fn preferred_height<P: IsA<gtk::Widget>>(&self, _: &P) -> (i32, i32) {
            (ICON_SIZE, ICON_SIZE)
        }

        fn render<P: IsA<gtk::Widget>>(
            &self,
            context: &Context,
            _: &P,
            _: &gdk::Rectangle,
            area: &gdk::Rectangle,
            _: gtk::CellRendererState,
        ) {
            if let Err(error) = self.draw(context, area) {
                glib::g_warning!("oxymeld", "Cannot draw an icon: {error}");
            }
        }
    }

    impl EmblemCellRenderer {
        fn draw(&self, context: &Context, area: &gdk::Rectangle) -> Result<(), gtk::cairo::Error> {
            context.translate(area.x().into(), area.y().into());
            context.rectangle(0.0, 0.0, area.width().into(), area.height().into());
            context.clip();
            context.push_group();
            let name = self.icon_name.borrow().clone().filter(|n| !n.is_empty());
            if let Some(icon) = name.and_then(|name| load_icon(&name, ICON_SIZE)) {
                context.set_operator(Operator::Source);
                // Assumes square icons of the requested size
                let y = f64::from((area.height() - icon.height()) / 2);
                context.set_source_pixbuf(&icon, 0.0, y);
                context.rectangle(0.0, y, icon.width().into(), icon.height().into());
                context.fill()?;
                if let Some(tint) = self.icon_tint.get() {
                    self.tint(context, tint)?;
                }
                let emblem = self.emblem_name.borrow().clone().filter(|n| !n.is_empty());
                if let Some(emblem) = emblem.and_then(|name| load_icon(&name, EMBLEM_SIZE)) {
                    let x = f64::from(ICON_SIZE - EMBLEM_SIZE);
                    context.set_operator(Operator::Over);
                    context.set_source_pixbuf(&emblem, x, 0.0);
                    context.rectangle(x, 0.0, area.width().into(), EMBLEM_SIZE.into());
                    context.fill()?;
                }
            }
            context.pop_group_to_source()?;
            context.set_operator(Operator::Over);
            context.paint()
        }

        fn tint(&self, context: &Context, tint: gdk::RGBA) -> Result<(), gtk::cairo::Error> {
            let (r, g, b) = (tint.red(), tint.green(), tint.blue());
            // Adjust the colour by its difference from a brightness that has been found to be
            // satisfying
            let luma = (r + r + b + g + g + g) / 6.0;
            let extra = (1.2 - luma) / 3.0;
            let [r, g, b] = [r, g, b].map(|x| (x + extra).min(1.0));
            context.set_source_rgba(r, g, b, 0.4);
            context.set_operator(Operator::Atop);
            context.paint()
        }
    }
}

glib::wrapper! {
    pub struct EmblemCellRenderer(ObjectSubclass<imp::EmblemCellRenderer>)
        @extends gtk::CellRenderer;
}

impl Default for EmblemCellRenderer {
    fn default() -> Self {
        glib::Object::new()
    }
}
