// SPDX-FileCopyrightText: 2019 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/chunkmap.py` of Meld 3.24.1.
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

//! The overview of all changes beside a pane; a port of `meld/chunkmap.py`.

use crate::buffer::BufferPlaces;
use crate::misc::guard;
use crate::settings::meld_settings;
use crate::sourceview::MeldSourceView;
use crate::style::{common_theme, ColourMap};
use crate::ui::gtkutil::{fill_rect, is_text_measured, iter_at_location};
use gtk::gdk::RGBA;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{glib, graphene, gsk};
use oxymeld_core::matchers::myers::DiffChunk;
use std::cell::{Cell, OnceCell, RefCell};

/// Areas to colour, as fractions of the height, by the name of the change's tag
pub type TaggedAreas = Vec<(&'static str, Vec<(f64, f64)>)>;

const OVERDRAW_PADDING: f32 = 2.0;
const HANDLE_OVERDRAW_ALPHA: f32 = 0.2;
const HANDLE_OUTLINE_ALPHA: f32 = 0.4;

/// What a map shows
pub trait MapSource {
    /// The adjustment with which the mapped view is scrolled
    fn adjustment(&self) -> gtk::Adjustment;
    /// The part of the height that the map uses
    fn height_scale(&self) -> f64 {
        1.0
    }
    /// Whether the heights of all lines are known
    fn is_measured(&self) -> bool {
        true
    }
    fn areas_by_tag(&self) -> TaggedAreas;
    fn scroll_to_location(&self, location: f64, animate: bool);
}

pub fn add_area(areas: &mut TaggedAreas, tag: &'static str, area: (f64, f64)) {
    match areas.iter_mut().find(|(t, _)| *t == tag) {
        Some((_, list)) => list.push(area),
        None => areas.push((tag, vec![area])),
    }
}

fn border(snapshot: &gtk::Snapshot, colour: Option<&RGBA>, [x, y, width, height]: [f32; 4]) {
    if width <= 2.0 || height <= 2.0 {
        fill_rect(snapshot, colour, [x, y, width, height]);
    } else if let Some(&colour) = colour {
        let rect = graphene::Rect::new(x, y, width, height);
        let outline = gsk::RoundedRect::from_rect(rect, 0.0);
        snapshot.append_border(&outline, &[1.0; 4], &[colour; 4]);
    }
}

mod imp {
    use super::*;

    struct CachedMap {
        node: Option<gsk::RenderNode>,
        is_measured: bool,
        size: (i32, f64),
    }

    #[derive(Default)]
    pub struct ChunkMap {
        pub source: OnceCell<Box<dyn MapSource>>,
        cached_map: RefCell<Option<CachedMap>>,
        colours: RefCell<(ColourMap, ColourMap)>,
        settings_handler: RefCell<Option<glib::SignalHandlerId>>,
        drag_start: Cell<f64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChunkMap {
        const NAME: &'static str = "ChunkMap";
        type Type = super::ChunkMap;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("chunk-map");
        }
    }

    impl ObjectImpl for ChunkMap {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.set_width_request(15);
            obj.set_overflow(gtk::Overflow::Hidden);

            let drag = gtk::GestureDrag::new();
            let weak = obj.downgrade();
            drag.connect_drag_begin(move |_, _, y| {
                if let Some(obj) = weak.upgrade() {
                    obj.imp().drag_start.set(y);
                    guard(|| obj.imp().scroll_fraction(y, true));
                }
            });
            let weak = obj.downgrade();
            drag.connect_drag_update(move |_, _, y| {
                if let Some(obj) = weak.upgrade().filter(|_| y != 0.0) {
                    guard(|| obj.imp().scroll_fraction(obj.imp().drag_start.get() + y, false));
                }
            });
            obj.add_controller(drag);

            self.colours.replace(common_theme());
            let weak = obj.downgrade();
            let handler = meld_settings().connect_changed(move |_, key| {
                if let Some(obj) = weak.upgrade().filter(|_| key == "style-scheme") {
                    obj.imp().colours.replace(common_theme());
                    obj.redraw();
                }
            });
            self.settings_handler.replace(Some(handler));
        }

        fn dispose(&self) {
            if let Some(handler) = self.settings_handler.take() {
                meld_settings().disconnect(handler);
            }
        }
    }

    impl WidgetImpl for ChunkMap {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let Some(source) = self.source.get() else { return };
            let adjustment = source.adjustment();
            let (width, height) = (self.obj().width(), self.obj().height());
            if adjustment.upper() <= 0.0 || width <= 0 || height <= 0 {
                return;
            }
            let height = f64::from(height) * source.height_scale();
            self.draw_map(snapshot, &**source, width, height);

            // The visible part
            let text = self.obj().color();
            let with_alpha = |alpha| RGBA::new(text.red(), text.green(), text.blue(), alpha);
            let y = (height * adjustment.value() / adjustment.upper()).round_ties_even();
            let h = (height * adjustment.page_size() / adjustment.upper()).round_ties_even();
            let rect = [0.0, y as f32, width as f32, (h as f32).max(1.0)];
            fill_rect(snapshot, Some(&with_alpha(HANDLE_OVERDRAW_ALPHA)), rect);
            border(snapshot, Some(&with_alpha(HANDLE_OUTLINE_ALPHA)), rect);
        }

        fn system_setting_changed(&self, settings: &gtk::SystemSetting) {
            self.parent_system_setting_changed(settings);
            self.cached_map.take();
        }
    }

    impl ChunkMap {
        pub fn clear(&self) {
            self.cached_map.take();
        }

        fn draw_map(
            &self,
            snapshot: &gtk::Snapshot,
            source: &dyn MapSource,
            width: i32,
            height: f64,
        ) {
            // A map that was drawn before all lines were measured has to follow the changing
            // heights.
            let is_measured = source.is_measured();
            let is_current = |cached: &CachedMap| {
                cached.is_measured == is_measured
                    && cached.size.0 == width
                    && (cached.size.1 - height).abs() < 1.0
            };
            if !self.cached_map.borrow().as_ref().is_some_and(is_current) {
                let map = gtk::Snapshot::new();
                self.draw_areas(&map, source.areas_by_tag(), width, height);
                let cached = CachedMap { node: map.to_node(), is_measured, size: (width, height) };
                self.cached_map.replace(Some(cached));
            }
            if let Some(node) = self.cached_map.borrow().as_ref().and_then(|c| c.node.as_ref()) {
                snapshot.append_node(node);
            }
        }

        fn draw_areas(&self, map: &gtk::Snapshot, areas: TaggedAreas, width: i32, height: f64) {
            // There is no other function for colours that have a name in the style sheet.
            #[allow(deprecated)]
            let lookup =
                |name, default| self.obj().style_context().lookup_color(name).unwrap_or(default);
            let base = lookup("view_bg_color", RGBA::WHITE);
            let outline = lookup("borders", RGBA::new(0.95, 0.95, 0.95, 1.0));
            let (x, width) = (OVERDRAW_PADDING, width as f32 - 2.0 * OVERDRAW_PADDING);
            fill_rect(map, Some(&base), [x, 0.0, width, height as f32]);

            let theme = self.colours.borrow();
            for (tag, areas) in areas {
                let mut rects: Vec<[f32; 4]> = Vec::new();
                for (start, end) in areas {
                    let y0 = (start * height).round_ties_even() as f32;
                    let y1 = (end * height).round_ties_even() as f32;
                    // Also changes without lines on this side are visible.
                    let rect =
                        if y1 > y0 { [x, y0, width, y1 - y0] } else { [x, y0 - 1.0, width, 2.0] };
                    // Areas that are drawn alike are drawn once.  With very many changes most of
                    // them are.
                    if rects.last() != Some(&rect) {
                        rects.push(rect);
                    }
                }
                for rect in &rects {
                    fill_rect(map, theme.0.get(tag), *rect);
                }
                for rect in rects {
                    border(map, theme.1.get(tag), rect);
                }
            }
            border(map, Some(&outline), [x, -1.0, width, height as f32 + 1.0]);
        }

        /// Scroll the mapped view to the place that belongs to a position in the map.
        fn scroll_fraction(&self, position: f64, animate: bool) {
            let Some(source) = self.source.get() else { return };
            let height = source.height_scale() * f64::from(self.obj().height());
            if height > 0.0 {
                let range = source.adjustment().upper() - source.adjustment().lower();
                source.scroll_to_location(position / height * range, animate);
            }
        }
    }
}

glib::wrapper! {
    pub struct ChunkMap(ObjectSubclass<imp::ChunkMap>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ChunkMap {
    pub fn new(source: impl MapSource + 'static) -> Self {
        let map: Self = glib::Object::new();
        let adjustment = source.adjustment();
        // The cell of a new object is empty.
        let _ = map.imp().source.set(Box::new(source));
        map.redraw_with(&adjustment);
        adjustment.connect_value_changed(glib::clone!(
            #[weak]
            map,
            move |_| map.queue_draw()
        ));
        map
    }

    /// Draw again when the limits of an adjustment change.
    pub fn redraw_with(&self, adjustment: &gtk::Adjustment) {
        let map = self;
        adjustment.connect_changed(glib::clone!(
            #[weak]
            map,
            move |_| map.queue_draw()
        ));
    }

    /// Draw a new map, because the changes or the places of the lines are others.
    pub fn redraw(&self) {
        self.imp().clear();
        self.queue_draw();
    }
}

/// The changes in a text
struct TextSource {
    view: MeldSourceView,
    adjustment: gtk::Adjustment,
    /// The other panes; their maps have the same scale
    paired: Vec<gtk::Adjustment>,
    chunks: Box<dyn Fn() -> Vec<DiffChunk>>,
}

impl MapSource for TextSource {
    fn adjustment(&self) -> gtk::Adjustment {
        self.adjustment.clone()
    }

    fn height_scale(&self) -> f64 {
        let own = self.adjustment.upper();
        let highest = self.paired.iter().map(|a| a.upper()).fold(own, f64::max);
        if own > 0.0 {
            own / highest
        } else {
            1.0
        }
    }

    fn is_measured(&self) -> bool {
        is_text_measured(&self.view)
    }

    fn areas_by_tag(&self) -> TaggedAreas {
        let mut areas = TaggedAreas::new();
        let (view, buffer) = (&self.view, self.view.buffer());
        if !is_text_measured(view) {
            // Assume equal heights until they are known.
            let count = f64::from(buffer.line_count());
            for chunk in (self.chunks)() {
                let area = (chunk.start_a as f64 / count, chunk.end_a as f64 / count);
                add_area(&mut areas, chunk.tag.as_str(), area);
            }
            return areas;
        }
        let (y, height) = view.line_yrange(&buffer.end_iter());
        let max_y = f64::from(y + height);
        for chunk in (self.chunks)() {
            let range = |line: i64| view.line_yrange(&buffer.start_of_line(line as i32));
            let (y0, _) = range(chunk.start_a);
            let y1 = if chunk.start_a == chunk.end_a {
                y0
            } else {
                let (y, height) = range(chunk.end_a - 1);
                y + height
            };
            let area = (f64::from(y0) / max_y, f64::from(y1) / max_y);
            add_area(&mut areas, chunk.tag.as_str(), area);
        }
        areas
    }

    fn scroll_to_location(&self, location: f64, animate: bool) {
        if animate {
            let mut place = iter_at_location(&self.view, 0, location as i32);
            self.view.scroll_to_iter(&mut place, 0.0, true, 1.0, 0.5);
        } else {
            self.adjustment.set_value(location);
        }
    }
}

/// A map of the changes in a text.  `adjustments` are those of all panes.
pub fn text_map(
    view: &MeldSourceView,
    adjustments: &[gtk::Adjustment],
    pane: usize,
    chunks: impl Fn() -> Vec<DiffChunk> + 'static,
) -> ChunkMap {
    let mut paired = adjustments.to_vec();
    let adjustment = paired.remove(pane);
    let view = view.clone();
    let source = TextSource {
        view: view.clone(),
        adjustment,
        paired: paired.clone(),
        chunks: Box::new(chunks),
    };
    let map = ChunkMap::new(source);
    // The scale depends on the heights of all texts.
    for adjustment in &paired {
        map.redraw_with(adjustment);
    }
    view.connect_wrap_mode_notify(glib::clone!(
        #[weak]
        map,
        move |_| map.redraw()
    ));
    map
}
