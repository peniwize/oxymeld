// SPDX-FileCopyrightText: 2013-2014 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2010 Jesse van den Kieboom
// SPDX-FileCopyrightText: 2015 Kai Willadsen
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/gutterrendererchunk.py` of Meld 3.24.1.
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

//! Line numbers with the colours of changes; a port of `meld/gutterrendererchunk.py`.

use crate::settings::{meld_settings, MeldSettings};
use crate::sourceview::MeldSourceView;
use crate::style::{common_theme, ColourMap};
use crate::template::guard;
use crate::ui::gtkutil::set_source;
use glib::translate::*;
use gtk::gdk::{Rectangle, RGBA};
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{cairo, glib, pango, TextIter};
use oxymeld_core::matchers::myers::DiffChunk;
use sourceview4::ffi;
use sourceview4::prelude::*;
use std::cell::{Cell, OnceCell, RefCell};

/// Finds the change in a line.
pub type ChunkAtLine = Box<dyn Fn(i32) -> Option<DiffChunk>>;

/// The colours of the current change: the usual ones, made lighter.
pub fn chunk_highlights(fill_colours: &ColourMap) -> ColourMap {
    let alpha = fill_colours.get("current-chunk-highlight").map_or(0.0, |c| c.alpha());
    let mix = |c: f64| alpha + c * (1.0 - alpha);
    fill_colours
        .iter()
        .map(|(&tag, c)| {
            (tag, RGBA::new(mix(c.red()), mix(c.green()), mix(c.blue()), mix(c.alpha())))
        })
        .collect()
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct GutterRendererChunkLines {
        pub chunk_at_line: OnceCell<ChunkAtLine>,
        /// The change in the line that is being drawn
        chunk: Cell<Option<DiffChunk>>,
        fill_colours: RefCell<ColourMap>,
        line_colours: RefCell<ColourMap>,
        highlights: RefCell<ColourMap>,
        /// The background of the view's surroundings.  GTK does not draw it in gutters.
        background: Cell<Option<RGBA>>,
        num_digits: Cell<i32>,
        font: RefCell<String>,
        changed_handler: RefCell<Option<(gtk::TextBuffer, glib::SignalHandlerId)>>,
        settings_handler: RefCell<Option<glib::SignalHandlerId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for GutterRendererChunkLines {
        const NAME: &'static str = "GutterRendererChunkLines";
        type Type = super::GutterRendererChunkLines;
        type ParentType = sourceview4::GutterRendererText;

        fn class_init(class: &mut Self::Class) {
            let class = class as *mut _ as *mut ffi::GtkSourceGutterRendererClass;
            unsafe {
                (*class).draw = Some(draw);
                (*class).query_data = Some(query_data);
                (*class).change_buffer = Some(change_buffer);
            }
        }
    }

    crate::subclassable!(
        GutterRendererChunkLines: sourceview4::GutterRendererText, sourceview4::GutterRenderer
    );

    unsafe fn instance<'a>(
        renderer: *mut ffi::GtkSourceGutterRenderer,
    ) -> &'a GutterRendererChunkLines {
        (*(renderer as *mut <GutterRendererChunkLines as ObjectSubclass>::Instance)).imp()
    }

    unsafe extern "C" fn draw(
        renderer: *mut ffi::GtkSourceGutterRenderer,
        context: *mut cairo::ffi::cairo_t,
        background_area: *mut gtk::gdk::ffi::GdkRectangle,
        cell_area: *mut gtk::gdk::ffi::GdkRectangle,
        start: *mut gtk::ffi::GtkTextIter,
        end: *mut gtk::ffi::GtkTextIter,
        state: ffi::GtkSourceGutterRendererState,
    ) {
        let parent = GutterRendererChunkLines::type_data().as_ref().parent_class();
        if let Some(f) = (*(parent as *mut ffi::GtkSourceGutterRendererClass)).draw {
            f(renderer, context, background_area, cell_area, start, end, state);
        }
        let context: Borrowed<cairo::Context> = from_glib_borrow(context);
        let area: Borrowed<Rectangle> = from_glib_borrow(background_area);
        let start: Borrowed<TextIter> = from_glib_borrow(start);
        guard(|| instance(renderer).draw_chunk(&context, &area, start.line()));
    }

    unsafe extern "C" fn query_data(
        renderer: *mut ffi::GtkSourceGutterRenderer,
        start: *mut gtk::ffi::GtkTextIter,
        _end: *mut gtk::ffi::GtkTextIter,
        state: ffi::GtkSourceGutterRendererState,
    ) {
        let start: Borrowed<TextIter> = from_glib_borrow(start);
        let is_cursor_line = state & ffi::GTK_SOURCE_GUTTER_RENDERER_STATE_CURSOR != 0;
        guard(|| instance(renderer).prepare_line(start.line(), is_cursor_line));
    }

    unsafe extern "C" fn change_buffer(
        renderer: *mut ffi::GtkSourceGutterRenderer,
        _old_buffer: *mut gtk::ffi::GtkTextBuffer,
    ) {
        guard(|| instance(renderer).connect_buffer());
    }

    impl ObjectImpl for GutterRendererChunkLines {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.set_alignment_mode(sourceview4::GutterRendererAlignmentMode::First);
            obj.set_padding(3, 0);
            obj.set_alignment(0.5, 0.5);

            let settings = meld_settings();
            self.font.replace(settings.font().to_string());
            self.update_setting(&settings, "style-scheme");
            let weak = obj.downgrade();
            let handler = settings.connect_changed(move |settings, key| {
                if let Some(obj) = weak.upgrade() {
                    obj.imp().update_setting(settings, key);
                }
            });
            self.settings_handler.replace(Some(handler));

            obj.connect_view_notify(|obj| {
                let Some(view) = obj.view() else { return };
                let weak = obj.downgrade();
                view.connect_style_updated(move |view| {
                    if let Some(obj) = weak.upgrade() {
                        obj.imp().update_style(view.upcast_ref());
                    }
                });
            });
        }

        fn dispose(&self) {
            if let Some(handler) = self.settings_handler.take() {
                meld_settings().disconnect(handler);
            }
            self.disconnect_buffer();
        }
    }

    impl GutterRendererChunkLines {
        fn update_setting(&self, _settings: &MeldSettings, key: &str) {
            if key == "style-scheme" {
                let (fill, line) = common_theme();
                self.highlights.replace(chunk_highlights(&fill));
                self.fill_colours.replace(fill);
                self.line_colours.replace(line);
            }
        }

        fn update_style(&self, view: &gtk::Widget) {
            self.background.set(None);
            let context = view.style_context();
            let font = context.font(context.state()).to_string();
            let is_other = *self.font.borrow() != font;
            self.font.replace(font);
            self.update_size(is_other);
        }

        fn disconnect_buffer(&self) {
            if let Some((buffer, handler)) = self.changed_handler.take() {
                buffer.disconnect(handler);
            }
        }

        fn connect_buffer(&self) {
            self.disconnect_buffer();
            let Some(buffer) = self.obj().view().and_then(|v| v.buffer()) else { return };
            let weak = self.obj().downgrade();
            let handler = buffer.connect_changed(move |_| {
                if let Some(obj) = weak.upgrade() {
                    obj.imp().update_size(false);
                }
            });
            self.changed_handler.replace(Some((buffer, handler)));
            self.update_size(false);
        }

        /// Set the width for the number of lines, at least for two digits.
        fn update_size(&self, force: bool) {
            let Some(view) = self.obj().view() else { return };
            let Some(buffer) = view.buffer() else { return };
            let lines = buffer.line_count().max(99);
            let digits = (f64::from(lines).ln() / 10f64.ln()).ceil() as i32;
            if self.num_digits.replace(digits) == digits && !force {
                return;
            }
            let layout = view.create_pango_layout(None);
            layout.set_markup(&format!("<b>{lines}</b>"));
            self.obj().set_size(layout.size().0 / pango::SCALE);
        }

        fn background(&self, view: Option<&gtk::TextView>) -> Option<RGBA> {
            if self.background.get().is_none() {
                let colour = view?.style_context().lookup_color("theme_bg_color");
                self.background.set(colour);
            }
            self.background.get()
        }

        fn prepare_line(&self, line: i32, is_cursor_line: bool) {
            let obj = self.obj();
            let chunk = self.chunk_at_line.get().and_then(|f| f(line));
            self.chunk.set(chunk);
            let view = obj.view();
            let is_current = |c: &DiffChunk| {
                view.and_downcast_ref::<MeldSourceView>().is_some_and(|v| v.is_current_chunk(c))
            };
            let colour = match chunk {
                Some(c) if c.start_a != c.end_a => {
                    let colours =
                        if is_current(&c) { &self.highlights } else { &self.fill_colours };
                    colours.borrow().get(c.tag.as_str()).copied()
                }
                _ => self.background(view.as_ref()),
            };
            obj.set_background(colour.as_ref());
            let number = line + 1;
            if is_cursor_line {
                obj.set_markup(&format!("<b>{number}</b>"));
            } else {
                obj.set_markup(&number.to_string());
            }
        }

        /// Draw the borders of a change, above its first and below its last line.
        fn draw_chunk(&self, context: &cairo::Context, area: &Rectangle, line: i32) {
            let Some(chunk) = self.chunk.get() else { return };
            let line = i64::from(line);
            let is_first = line == chunk.start_a;
            let is_last = line == chunk.end_a - 1;
            if !is_first && !is_last {
                return;
            }
            let (x, y) = (f64::from(area.x() - 1), f64::from(area.y()));
            let width = f64::from(area.width() + 2);
            let height = if chunk.start_a == chunk.end_a { 1 } else { area.height() };
            context.set_line_width(1.0);
            set_source(context, self.line_colours.borrow().get(chunk.tag.as_str()));
            if is_first {
                context.move_to(x, y + 0.5);
                context.rel_line_to(width, 0.0);
            }
            if is_last {
                context.move_to(x, y - 0.5 + f64::from(height));
                context.rel_line_to(width, 0.0);
            }
            // cairo keeps an error itself; there is nothing to do about it here.
            let _ = context.stroke();
        }
    }
}

glib::wrapper! {
    pub struct GutterRendererChunkLines(ObjectSubclass<imp::GutterRendererChunkLines>)
        @extends sourceview4::GutterRendererText, sourceview4::GutterRenderer;
}

impl GutterRendererChunkLines {
    pub fn new(chunk_at_line: impl Fn(i32) -> Option<DiffChunk> + 'static) -> Self {
        let renderer: Self = glib::Object::new();
        // The cell of a new object is empty.
        let _ = renderer.imp().chunk_at_line.set(Box::new(chunk_at_line));
        renderer
    }
}
