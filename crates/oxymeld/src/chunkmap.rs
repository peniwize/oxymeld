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

use crate::settings::meld_settings;
use crate::style::{common_theme, ColourMap};
use crate::treehelpers::next_sibling;
use crate::ui::gtkutil::{is_text_measured, iter_at_location, set_source};
use glib::Properties;
use gtk::cairo::{self, Context};
use gtk::gdk::RGBA;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib};
use oxymeld_core::matchers::myers::DiffChunk;
use std::cell::{Cell, OnceCell, RefCell};

/// Areas to colour, as fractions of the height, by the name of the change's tag
type TaggedAreas = Vec<(&'static str, Vec<(f64, f64)>)>;

const OVERDRAW_PADDING: f64 = 2.0;
const HANDLE_OVERDRAW_ALPHA: f64 = 0.2;
const HANDLE_OUTLINE_ALPHA: f64 = 0.4;

/// What maps of text and of folders have in common.
#[derive(Default)]
pub struct MapState {
    have_grab: Cell<bool>,
    cached_map: RefCell<Option<CachedMap>>,
    colours: RefCell<(ColourMap, ColourMap)>,
    settings_handler: RefCell<Option<glib::SignalHandlerId>>,
    controllers: OnceCell<(gtk::GestureMultiPress, gtk::EventControllerMotion)>,
}

#[derive(Clone)]
struct CachedMap {
    surface: cairo::Surface,
    is_measured: bool,
    height: f64,
}

trait ChunkMapImpl: WidgetImpl
where
    <Self as ObjectSubclass>::Type: IsA<gtk::Widget>,
{
    fn map_state(&self) -> &MapState;
    /// The adjustment with which the mapped view is scrolled
    fn scroll_adjustment(&self) -> Option<gtk::Adjustment>;
    fn mapped_view(&self) -> Option<gtk::Widget>;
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

fn clear_cached_map<T: ChunkMapImpl>(map: &T)
where
    T::Type: IsA<gtk::Widget>,
{
    map.map_state().cached_map.take();
}

fn construct_map<T: ChunkMapImpl>(map: &T)
where
    T::Type: IsA<gtk::Widget>,
{
    let obj = map.obj().clone().upcast::<gtk::Widget>();
    let weak = map.obj().downgrade();
    let click = gtk::GestureMultiPress::new(&obj);
    click.connect_pressed(glib::clone!(@strong weak => move |_, _, _, y| {
        let Some(obj) = weak.upgrade() else { return };
        scroll_fraction(obj.imp(), y, true);
        obj.grab_add();
        obj.imp().map_state().have_grab.set(true);
    }));
    click.connect_released(glib::clone!(@strong weak => move |_, _, _, _| {
        let Some(obj) = weak.upgrade() else { return };
        obj.grab_remove();
        obj.imp().map_state().have_grab.set(false);
    }));
    let motion = gtk::EventControllerMotion::new(&obj);
    motion.set_propagation_phase(gtk::PropagationPhase::Target);
    motion.connect_motion(glib::clone!(@strong weak => move |_, _, y| {
        let Some(obj) = weak.upgrade() else { return };
        if obj.imp().map_state().have_grab.get() {
            scroll_fraction(obj.imp(), y, false);
        }
    }));
    let _ = map.map_state().controllers.set((click, motion));

    if let Some(adjustment) = map.scroll_adjustment() {
        let redraw = move |_: &gtk::Adjustment| {
            if let Some(obj) = weak.upgrade() {
                obj.queue_draw();
            }
        };
        adjustment.connect_changed(redraw.clone());
        adjustment.connect_value_changed(redraw);
    }
}

fn realize_map<T: ChunkMapImpl>(map: &T)
where
    T::Type: IsA<gtk::Widget>,
{
    let state = map.map_state();
    if map.scroll_adjustment().is_none() {
        glib::g_critical!("oxymeld", "{} initialized without an adjustment", T::NAME);
        return;
    }
    map.obj().set_events(
        gdk::EventMask::POINTER_MOTION_MASK
            | gdk::EventMask::BUTTON_PRESS_MASK
            | gdk::EventMask::BUTTON_RELEASE_MASK,
    );
    state.colours.replace(common_theme());
    if state.settings_handler.borrow().is_none() {
        let weak = map.obj().downgrade();
        let handler = meld_settings().connect_changed(move |_, key| {
            if let Some(obj) = weak.upgrade().filter(|_| key == "style-scheme") {
                obj.imp().map_state().colours.replace(common_theme());
                clear_cached_map(obj.imp());
            }
        });
        state.settings_handler.replace(Some(handler));
    }
}

fn dispose_map(state: &MapState) {
    if let Some(handler) = state.settings_handler.take() {
        meld_settings().disconnect(handler);
    }
}

struct BaseColours {
    base: RGBA,
    border: RGBA,
    handle_overdraw: RGBA,
    handle_outline: RGBA,
}

fn base_colours(view: &gtk::Widget) -> BaseColours {
    let context = view.style_context();
    let lookup = |name, default| context.lookup_color(name).unwrap_or(default);
    let text = lookup("theme_text_color", RGBA::BLACK);
    let with_alpha = |alpha| RGBA::new(text.red(), text.green(), text.blue(), alpha);
    BaseColours {
        base: lookup("theme_base_color", RGBA::WHITE),
        border: lookup("borders", RGBA::new(0.95, 0.95, 0.95, 1.0)),
        handle_overdraw: with_alpha(HANDLE_OVERDRAW_ALPHA),
        handle_outline: with_alpha(HANDLE_OUTLINE_ALPHA),
    }
}

fn draw_map<T: ChunkMapImpl>(map: &T, context: &Context) -> glib::Propagation
where
    T::Type: IsA<gtk::Widget>,
{
    let (Some(adjustment), Some(view)) = (map.scroll_adjustment(), map.mapped_view()) else {
        return glib::Propagation::Proceed;
    };
    let (width, height) = (map.obj().allocated_width(), map.obj().allocated_height());
    if adjustment.upper() <= 0.0 || width <= 0 || height <= 0 {
        return glib::Propagation::Proceed;
    }
    // cairo keeps an error itself; there is nothing to do about it here.
    let _ = try_draw_map(map, context, &adjustment, &view, (width, height));
    glib::Propagation::Stop
}

fn try_draw_map<T: ChunkMapImpl>(
    map: &T,
    context: &Context,
    adjustment: &gtk::Adjustment,
    view: &gtk::Widget,
    (width, height): (i32, i32),
) -> Result<(), cairo::Error>
where
    T::Type: IsA<gtk::Widget>,
{
    let colours = base_colours(view);
    let x0 = OVERDRAW_PADDING + 0.5;
    let x1 = f64::from(width) - 2.0 * x0;
    let height_scale = f64::from(height) * map.height_scale();

    // A map that was drawn before all lines were measured has to follow the changing heights.
    let is_measured = map.is_measured();
    let is_current = |cached: &&CachedMap| {
        cached.is_measured == is_measured && (cached.height - height_scale).abs() < 1.0
    };
    let cached = map.map_state().cached_map.borrow().as_ref().filter(is_current).cloned();
    let surface = match cached {
        Some(cached) => cached.surface,
        None => {
            let content = cairo::Content::ColorAlpha;
            let surface = context.target().create_similar(content, width, height)?;
            let cached = Context::new(&surface)?;
            cached.set_line_width(1.0);
            cached.rectangle(x0, -0.5, x1, height_scale + 0.5);
            set_source(&cached, Some(&colours.base));
            cached.fill()?;

            let areas = map.areas_by_tag();
            let theme = map.map_state().colours.borrow();
            for (tag, areas) in areas {
                set_source(&cached, theme.0.get(tag));
                // Areas that are drawn alike are drawn once.  With very many changes most of them
                // are, and cairo gets slow with overlapping shapes.
                let mut last = None;
                for (start, end) in areas {
                    let y0 = (start * height_scale).round_ties_even() + 0.5;
                    let y1 = (end * height_scale).round_ties_even() - 0.5;
                    if last.replace((y0, y1)) != Some((y0, y1)) {
                        cached.rectangle(x0, y0, x1, y1 - y0);
                    }
                }
                cached.fill_preserve()?;
                set_source(&cached, theme.1.get(tag));
                cached.stroke()?;
            }

            cached.rectangle(x0, -0.5, x1, height_scale + 0.5);
            set_source(&cached, Some(&colours.border));
            cached.stroke()?;
            let cached = CachedMap { surface: surface.clone(), is_measured, height: height_scale };
            map.map_state().cached_map.replace(Some(cached));
            surface
        }
    };
    context.set_source_surface(&surface, 0.0, 0.0)?;
    context.paint()?;

    // The visible part
    context.set_line_width(1.0);
    set_source(context, Some(&colours.handle_overdraw));
    let y = adjustment.value() / adjustment.upper();
    let h = adjustment.page_size() / adjustment.upper();
    context.rectangle(
        x0 - OVERDRAW_PADDING,
        (height_scale * y).round_ties_even() + 0.5,
        x1 + 2.0 * OVERDRAW_PADDING,
        (height_scale * h).round_ties_even() - 1.0,
    );
    context.fill_preserve()?;
    set_source(context, Some(&colours.handle_outline));
    context.stroke()
}

/// Scroll the mapped view to the place that belongs to a position in the map.
fn scroll_fraction<T: ChunkMapImpl>(map: &T, position: f64, animate: bool)
where
    T::Type: IsA<gtk::Widget>,
{
    let Some(adjustment) = map.scroll_adjustment() else { return };
    let height = map.height_scale() * f64::from(map.obj().allocated_height());
    if height > 0.0 {
        let range = adjustment.upper() - adjustment.lower();
        map.scroll_to_location(position / height * range, animate);
    }
}

fn add_area(areas: &mut TaggedAreas, tag: &'static str, area: (f64, f64)) {
    match areas.iter_mut().find(|(t, _)| *t == tag) {
        Some((_, list)) => list.push(area),
        None => areas.push((tag, vec![area])),
    }
}

mod text_imp {
    use super::*;

    #[derive(Default, Properties)]
    #[properties(wrapper_type = super::TextViewChunkMap)]
    pub struct TextViewChunkMap {
        state: MapState,
        pub chunks: RefCell<Vec<DiffChunk>>,
        #[property(get, construct_only)]
        adjustment: RefCell<Option<gtk::Adjustment>>,
        #[property(get, construct_only)]
        textview: RefCell<Option<gtk::TextView>>,
        /// The other panes, for maps with a common scale
        #[property(name = "paired-adjustment-1", get, construct_only)]
        paired_adjustment_1: RefCell<Option<gtk::Adjustment>>,
        #[property(name = "paired-adjustment-2", get, construct_only)]
        paired_adjustment_2: RefCell<Option<gtk::Adjustment>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TextViewChunkMap {
        const NAME: &'static str = "TextViewChunkMap";
        type Type = super::TextViewChunkMap;
        type ParentType = gtk::DrawingArea;
    }

    #[glib::derived_properties]
    impl ObjectImpl for TextViewChunkMap {
        fn constructed(&self) {
            self.parent_constructed();
            construct_map(self);
            if let Some(view) = &*self.textview.borrow() {
                let weak = self.obj().downgrade();
                view.connect_wrap_mode_notify(move |_| {
                    if let Some(obj) = weak.upgrade() {
                        obj.imp().redraw();
                    }
                });
            }
            // The scale depends on the heights of all texts.
            for adjustment in [&self.paired_adjustment_1, &self.paired_adjustment_2] {
                if let Some(adjustment) = &*adjustment.borrow() {
                    let weak = self.obj().downgrade();
                    adjustment.connect_changed(move |_| {
                        if let Some(obj) = weak.upgrade() {
                            obj.queue_draw();
                        }
                    });
                }
            }
        }

        fn dispose(&self) {
            dispose_map(&self.state);
        }
    }

    impl WidgetImpl for TextViewChunkMap {
        fn realize(&self) {
            realize_map(self);
            self.parent_realize();
        }

        fn size_allocate(&self, allocation: &gtk::Allocation) {
            clear_cached_map(self);
            self.parent_size_allocate(allocation);
        }

        fn draw(&self, context: &Context) -> glib::Propagation {
            draw_map(self, context)
        }
    }

    impl DrawingAreaImpl for TextViewChunkMap {}

    impl TextViewChunkMap {
        pub fn redraw(&self) {
            clear_cached_map(self);
            self.obj().queue_draw();
        }
    }

    impl ChunkMapImpl for TextViewChunkMap {
        fn map_state(&self) -> &MapState {
            &self.state
        }

        fn scroll_adjustment(&self) -> Option<gtk::Adjustment> {
            self.adjustment.borrow().clone()
        }

        fn mapped_view(&self) -> Option<gtk::Widget> {
            self.textview.borrow().clone().map(|v| v.upcast())
        }

        fn height_scale(&self) -> f64 {
            let upper = |a: &RefCell<Option<gtk::Adjustment>>| {
                a.borrow().as_ref().map_or(0.0, |a| a.upper())
            };
            let own = upper(&self.adjustment);
            let paired = upper(&self.paired_adjustment_1).max(upper(&self.paired_adjustment_2));
            if own > 0.0 {
                own / own.max(paired)
            } else {
                1.0
            }
        }

        fn is_measured(&self) -> bool {
            self.textview.borrow().as_ref().is_none_or(is_text_measured)
        }

        fn areas_by_tag(&self) -> TaggedAreas {
            let mut areas = TaggedAreas::new();
            let Some(view) = self.textview.borrow().clone() else { return areas };
            let Some(buffer) = view.buffer() else { return areas };
            if !is_text_measured(&view) {
                // Assume equal heights until they are known.
                let count = f64::from(buffer.line_count());
                for chunk in &*self.chunks.borrow() {
                    let area = (chunk.start_a as f64 / count, chunk.end_a as f64 / count);
                    add_area(&mut areas, chunk.tag.as_str(), area);
                }
                return areas;
            }
            let (y, height) = view.line_yrange(&buffer.end_iter());
            let max_y = f64::from(y + height);
            for chunk in &*self.chunks.borrow() {
                let range = |line: i64| view.line_yrange(&buffer.iter_at_line(line as i32));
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
            let Some(view) = self.textview.borrow().clone() else { return };
            if animate {
                let mut place = iter_at_location(&view, 0, location as i32);
                view.scroll_to_iter(&mut place, 0.0, true, 1.0, 0.5);
            } else if let Some(adjustment) = self.scroll_adjustment() {
                adjustment.set_value(location);
            }
        }
    }
}

mod tree_imp {
    use super::*;

    /// The tag of the change in a row
    pub type RowTag = Box<dyn Fn(&gtk::TreeModel, &gtk::TreeIter) -> Option<&'static str>>;

    #[derive(Default, Properties)]
    #[properties(wrapper_type = super::TreeViewChunkMap)]
    pub struct TreeViewChunkMap {
        state: MapState,
        pub row_tag: RefCell<Option<RowTag>>,
        #[property(get, construct_only)]
        adjustment: RefCell<Option<gtk::Adjustment>>,
        #[property(get, construct_only)]
        treeview: RefCell<Option<gtk::TreeView>>,
        #[property(name = "treeview-idx", get, construct_only)]
        treeview_idx: Cell<i32>,
        model_signals: RefCell<Option<(gtk::TreeModel, Vec<glib::SignalHandlerId>)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TreeViewChunkMap {
        const NAME: &'static str = "TreeViewChunkMap";
        type Type = super::TreeViewChunkMap;
        type ParentType = gtk::DrawingArea;
    }

    #[glib::derived_properties]
    impl ObjectImpl for TreeViewChunkMap {
        fn constructed(&self) {
            self.parent_constructed();
            construct_map(self);
            let Some(view) = self.treeview.borrow().clone() else { return };
            let weak = self.obj().downgrade();
            let clear = move || {
                if let Some(obj) = weak.upgrade() {
                    clear_cached_map(obj.imp());
                }
            };
            view.connect_row_collapsed(glib::clone!(@strong clear => move |_, _, _| clear()));
            view.connect_row_expanded(move |_, _, _| clear());
            let weak = self.obj().downgrade();
            view.connect_model_notify(move |_| {
                if let Some(obj) = weak.upgrade() {
                    obj.imp().connect_model();
                }
            });
            self.connect_model();
        }

        fn dispose(&self) {
            self.disconnect_model();
            dispose_map(&self.state);
        }
    }

    impl WidgetImpl for TreeViewChunkMap {
        fn realize(&self) {
            realize_map(self);
            self.parent_realize();
        }

        fn size_allocate(&self, allocation: &gtk::Allocation) {
            // With very many rows GTK allocates hundreds of times while it finds out their
            // heights.  The original draws a new map each time, which here only depends on the
            // rows and on its size.
            let old = self.obj().allocation();
            if (old.width(), old.height()) != (allocation.width(), allocation.height()) {
                clear_cached_map(self);
            }
            self.parent_size_allocate(allocation);
        }

        fn draw(&self, context: &Context) -> glib::Propagation {
            draw_map(self, context)
        }
    }

    impl DrawingAreaImpl for TreeViewChunkMap {}

    impl TreeViewChunkMap {
        fn disconnect_model(&self) {
            if let Some((model, handlers)) = self.model_signals.take() {
                for handler in handlers {
                    model.disconnect(handler);
                }
            }
        }

        fn connect_model(&self) {
            self.disconnect_model();
            clear_cached_map(self);
            let model = self.treeview.borrow().as_ref().and_then(|v| v.model());
            let Some(model) = model else { return };
            let weak = self.obj().downgrade();
            let connect = |signal| {
                let weak = weak.clone();
                model.connect_local(signal, false, move |_| {
                    clear_cached_map(weak.upgrade()?.imp());
                    None
                })
            };
            let signals = ["row-changed", "row-deleted", "row-inserted", "rows-reordered"];
            let handlers = signals.map(connect).into();
            self.model_signals.replace(Some((model, handlers)));
        }

        /// The tags of the visible rows, from top to bottom.
        fn row_tags(
            &self,
            view: &gtk::TreeView,
            model: &gtk::TreeModel,
        ) -> Vec<Option<&'static str>> {
            let row_tag = self.row_tag.borrow();
            let mut tags = Vec::new();
            // The original shows the first top level row and what is below it.
            let mut next = model.iter_first();
            let mut parents = Vec::new();
            while let Some(row) = next {
                tags.push(row_tag.as_ref().and_then(|f| f(model, &row)));
                // Only for rows with children, as finding a path takes long in large folders.
                let is_expanded = |_: &gtk::TreeIter| {
                    model.path(&row).is_some_and(|path| view.row_expanded(&path))
                };
                next = model.iter_children(Some(&row)).filter(is_expanded);
                let is_top = parents.is_empty() && next.is_none();
                if next.is_some() {
                    parents.push(row);
                } else if !is_top {
                    next = next_sibling(model, &row);
                    while next.is_none() && parents.len() > 1 {
                        next = parents.pop().and_then(|row| next_sibling(model, &row));
                    }
                }
            }
            tags
        }
    }

    impl ChunkMapImpl for TreeViewChunkMap {
        fn map_state(&self) -> &MapState {
            &self.state
        }

        fn scroll_adjustment(&self) -> Option<gtk::Adjustment> {
            self.adjustment.borrow().clone()
        }

        fn mapped_view(&self) -> Option<gtk::Widget> {
            self.treeview.borrow().clone().map(|v| v.upcast())
        }

        fn areas_by_tag(&self) -> TaggedAreas {
            let mut areas = TaggedAreas::new();
            let Some(view) = self.treeview.borrow().clone() else { return areas };
            let Some(model) = view.model() else { return areas };
            let tags = self.row_tags(&view, &model);
            let count = tags.len() as f64;
            let mut start = 0;
            for rows in tags.chunk_by(|a, b| a == b) {
                let end = start + rows.len();
                if let Some(tag) = rows[0] {
                    add_area(&mut areas, tag, (start as f64 / count, end as f64 / count));
                }
                start = end;
            }
            areas
        }

        fn scroll_to_location(&self, location: f64, animate: bool) {
            let Some(view) = self.treeview.borrow().clone() else { return };
            let Some(adjustment) = self.scroll_adjustment() else { return };
            if adjustment.upper() <= 0.0 {
                return;
            }
            let location = location - adjustment.page_size() / 2.0;
            if animate {
                view.scroll_to_point(-1, location as i32);
            } else {
                adjustment.set_value(location);
            }
        }
    }
}

glib::wrapper! {
    pub struct TextViewChunkMap(ObjectSubclass<text_imp::TextViewChunkMap>)
        @extends gtk::DrawingArea, gtk::Widget,
        @implements gtk::Buildable;
}

glib::wrapper! {
    pub struct TreeViewChunkMap(ObjectSubclass<tree_imp::TreeViewChunkMap>)
        @extends gtk::DrawingArea, gtk::Widget,
        @implements gtk::Buildable;
}

impl TextViewChunkMap {
    /// Set the changes, seen from the mapped pane.
    pub fn set_chunks(&self, chunks: Vec<DiffChunk>) {
        self.imp().chunks.replace(chunks);
        self.imp().redraw();
    }
}

impl TreeViewChunkMap {
    /// Set the function that gives the tag of the change in a row ("insert", "error",
    /// "replace"), or None for rows that are not marked.
    pub fn set_tag_func(
        &self,
        f: impl Fn(&gtk::TreeModel, &gtk::TreeIter) -> Option<&'static str> + 'static,
    ) {
        self.imp().row_tag.replace(Some(Box::new(f)));
    }
}
