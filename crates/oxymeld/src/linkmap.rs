// SPDX-FileCopyrightText: 2002-2006 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2009-2013 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/linkmap.py` of Meld 3.24.1.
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

//! The lines that connect changes in two panes; a port of `meld/linkmap.py`.

use crate::settings::meld_settings;
use crate::sourceview::{LinePositions, MeldSourceView};
use crate::style::{common_theme, ColourMap};
use crate::ui::gtkutil::set_source;
use gtk::cairo::Context;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use oxymeld_core::matchers::myers::DiffChunk;
use std::cell::RefCell;
use std::f64::consts::FRAC_PI_2;
use std::rc::Rc;

/// Corner radius of the ends of changes whose other end is not visible
const RADIUS: f64 = 3.0;

/// The changes between two panes that touch the given ranges of lines, and for each whether it
/// is the current one.
pub type PairChanges = Rc<dyn Fn([usize; 2], [(i64, i64); 2]) -> Vec<(DiffChunk, bool)>>;

mod imp {
    use super::*;

    pub struct Links {
        pub views: [MeldSourceView; 2],
        pub panes: [usize; 2],
        pub changes: PairChanges,
    }

    #[derive(Default)]
    pub struct LinkMap {
        pub links: RefCell<Option<Rc<Links>>>,
        pub colours: RefCell<(ColourMap, ColourMap)>,
        pub settings_handler: RefCell<Option<glib::SignalHandlerId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for LinkMap {
        const NAME: &'static str = "LinkMap";
        type Type = super::LinkMap;
        type ParentType = gtk::DrawingArea;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("link-map");
        }
    }

    impl ObjectImpl for LinkMap {
        fn dispose(&self) {
            if let Some(handler) = self.settings_handler.take() {
                meld_settings().disconnect(handler);
            }
        }
    }

    impl DrawingAreaImpl for LinkMap {}

    impl WidgetImpl for LinkMap {
        fn draw(&self, context: &Context) -> glib::Propagation {
            let links = self.links.borrow().clone();
            if let Some(links) = links {
                // cairo keeps an error itself; there is nothing to do about it here.
                let _ = self.draw_links(context, &links);
            }
            glib::Propagation::Proceed
        }
    }

    impl LinkMap {
        fn draw_links(&self, context: &Context, links: &Links) -> Result<(), gtk::cairo::Error> {
            let obj = self.obj();
            let views = &links.views;
            let visible = [0, 1].map(|i| views[i].visible_rect());
            let y_offset = [0, 1]
                .map(|i| views[i].translate_coordinates(&*obj, 0, 0).map_or(0, |(_, y)| y) + 1);
            let clip_y = y_offset[0].min(y_offset[1]) - 1;
            let clip_height = visible[0].height().max(visible[1].height()) + 2;
            let (width, height) = (obj.allocated_width(), obj.allocated_height());
            let (y, h) = (f64::from(clip_y), f64::from(clip_height));
            gtk::render_background(&obj.style_context(), context, 0.0, y, width.into(), h);
            context.set_line_width(1.0);

            let lines = [0, 1].map(|i| {
                let line = |y| i64::from(views[i].line_num_for_y(y));
                (line(visible[i].y()), line(visible[i].y() + height))
            });
            // For Bézier control points
            let x = [-0.5, f64::from(width) / 2.0, f64::from(width) + 0.5];
            let line_y = |i: usize, line: i64| {
                views[i].y_for_line_num(line as i32) - visible[i].y() + y_offset[i]
            };
            let colours = self.colours.borrow();
            for (c, is_current) in (links.changes)(links.panes, lines) {
                let (f0, f1) = (line_y(0, c.start_a), line_y(0, c.end_a));
                let (t0, t1) = (line_y(1, c.start_b), line_y(1, c.end_b));
                // The last pixel of the line before
                let f1 = if f1 == f0 { f1 } else { f1 - 1 };
                let t1 = if t1 == t0 { t1 } else { t1 - 1 };
                let is_hidden = |a: i32, b: i32| (a < 0 && b < 0) || (a > height && b > height);
                let [y_f0, y_f1, y_t0, y_t1] = [f0, f1, t0, t1].map(|y| f64::from(y) - 0.5);

                // Only the visible end is drawn if the other one is outside, for clarity.
                if is_hidden(t0, t1) {
                    if f0 == f1 {
                        continue;
                    }
                    context.arc(x[0], y_f0 + RADIUS, RADIUS, FRAC_PI_2 * 3.0, 0.0);
                    context.arc(x[0], y_f1 - RADIUS, RADIUS, 0.0, FRAC_PI_2);
                } else if is_hidden(f0, f1) {
                    if t0 == t1 {
                        continue;
                    }
                    let (up, left, down) = (FRAC_PI_2 * 3.0, FRAC_PI_2 * 2.0, FRAC_PI_2);
                    context.arc_negative(x[2], y_t0 + RADIUS, RADIUS, up, left);
                    context.arc_negative(x[2], y_t1 - RADIUS, RADIUS, left, down);
                } else {
                    context.move_to(x[0], y_f0);
                    context.curve_to(x[1], y_f0, x[1], y_t0, x[2], y_t0);
                    context.line_to(x[2], y_t1);
                    context.curve_to(x[1], y_t1, x[1], y_f1, x[0], y_f1);
                }
                context.close_path();

                let (fill, line) = &*colours;
                set_source(context, fill.get(c.tag.as_str()));
                context.fill_preserve()?;
                if is_current {
                    set_source(context, fill.get("current-chunk-highlight"));
                    context.fill_preserve()?;
                }
                set_source(context, line.get(c.tag.as_str()));
                context.stroke()?;
            }
            Ok(())
        }
    }
}

mod scroll_imp {
    use super::*;

    #[derive(Default)]
    pub struct ScrollLinkMap;

    #[glib::object_subclass]
    impl ObjectSubclass for ScrollLinkMap {
        const NAME: &'static str = "ScrollLinkMap";
        type Type = super::ScrollLinkMap;
        type ParentType = gtk::DrawingArea;
    }

    impl ObjectImpl for ScrollLinkMap {}
    impl WidgetImpl for ScrollLinkMap {}
    impl DrawingAreaImpl for ScrollLinkMap {}
}

glib::wrapper! {
    pub struct LinkMap(ObjectSubclass<imp::LinkMap>)
        @extends gtk::DrawingArea, gtk::Widget,
        @implements gtk::Buildable;
}

glib::wrapper! {
    /// The space between folder panes
    pub struct ScrollLinkMap(ObjectSubclass<scroll_imp::ScrollLinkMap>)
        @extends gtk::DrawingArea, gtk::Widget,
        @implements gtk::Buildable;
}

impl LinkMap {
    /// Connect the changes in two panes, given with their numbers.
    pub fn associate(
        &self,
        left: (&MeldSourceView, usize),
        right: (&MeldSourceView, usize),
        changes: PairChanges,
    ) {
        let mut ends = [left, right];
        if self.direction() == gtk::TextDirection::Rtl {
            ends.reverse();
        }
        let links =
            imp::Links { views: ends.map(|e| e.0.clone()), panes: ends.map(|e| e.1), changes };
        let imp = self.imp();
        imp.links.replace(Some(Rc::new(links)));
        imp.colours.replace(common_theme());
        if imp.settings_handler.borrow().is_none() {
            let handler = meld_settings().connect_changed(
                glib::clone!(@weak self as this => move |_, key| if key == "style-scheme" {
                    this.imp().colours.replace(common_theme());
                }),
            );
            imp.settings_handler.replace(Some(handler));
        }
    }
}
