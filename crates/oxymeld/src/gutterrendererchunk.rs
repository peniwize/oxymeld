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

use crate::misc::guard;
use crate::settings::{meld_settings, MeldSettings};
use crate::sourceview::MeldSourceView;
use crate::style::{common_theme, ColourMap};
use crate::ui::gtkutil::fill_rect;
use gtk::gdk::RGBA;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use oxymeld_core::matchers::myers::DiffChunk;
use sourceview5::prelude::*;
use sourceview5::subclass::prelude::*;
use sourceview5::GutterLines;
use std::cell::{Cell, OnceCell, RefCell};

/// The CSS class for numbers in the colour of the text
const PLAIN: &str = "plain-numbers";

/// Finds the change in a line.
pub type ChunkAtLine = Box<dyn Fn(i32) -> Option<DiffChunk>>;

/// The colours of the current change: the usual ones, made lighter.
pub fn chunk_highlights(fill_colours: &ColourMap) -> ColourMap {
    let alpha = fill_colours.get("current-chunk-highlight").map_or(0.0, |c| c.alpha());
    let mix = |c: f32| alpha + c * (1.0 - alpha);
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
        fill_colours: RefCell<ColourMap>,
        line_colours: RefCell<ColourMap>,
        highlights: RefCell<ColourMap>,
        num_digits: Cell<i32>,
        buffer_handlers: RefCell<Option<(gtk::TextBuffer, [glib::SignalHandlerId; 2])>>,
        settings_handler: RefCell<Option<glib::SignalHandlerId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for GutterRendererChunkLines {
        const NAME: &'static str = "GutterRendererChunkLines";
        type Type = super::GutterRendererChunkLines;
        type ParentType = sourceview5::GutterRendererText;
    }

    crate::subclassable!(GutterRendererChunkLines: sourceview5::GutterRendererText);

    impl ObjectImpl for GutterRendererChunkLines {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.set_alignment_mode(sourceview5::GutterRendererAlignmentMode::First);
            obj.set_xpad(3);
            obj.set_xalign(0.5);
            obj.set_yalign(0.5);

            let settings = meld_settings();
            self.update_setting(&settings, "style-scheme");
            let weak = obj.downgrade();
            let handler = settings.connect_changed(move |settings, key| {
                if let Some(obj) = weak.upgrade() {
                    obj.imp().update_setting(settings, key);
                }
            });
            self.settings_handler.replace(Some(handler));
        }

        fn dispose(&self) {
            if let Some(handler) = self.settings_handler.take() {
                meld_settings().disconnect(handler);
            }
            self.disconnect_buffer();
        }
    }

    impl WidgetImpl for GutterRendererChunkLines {
        /// As wide as the number of lines, at least two digits
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            if orientation == gtk::Orientation::Vertical {
                return self.parent_measure(orientation, for_size);
            }
            let obj = self.obj();
            let layout = obj.create_pango_layout(None);
            // All digits have the same width.
            layout.set_markup(&format!("<b>{}</b>", "0".repeat(self.digits() as usize)));
            let width = layout.pixel_size().0 + 2 * obj.xpad();
            (width, width, -1, -1)
        }
    }

    impl GutterRendererImpl for GutterRendererChunkLines {
        fn change_buffer(&self, old_buffer: Option<&sourceview5::Buffer>) {
            self.parent_change_buffer(old_buffer);
            guard(|| self.connect_buffer());
        }

        fn query_data(&self, lines: &GutterLines, line: u32) {
            let number = line + 1;
            if lines.is_cursor(line) {
                let obj = self.obj();
                if obj.has_css_class(PLAIN) {
                    let c = obj.color();
                    let [r, g, b] = [c.red(), c.green(), c.blue()].map(|c| (c * 255.0) as u8);
                    let colour = format!("#{r:02x}{g:02x}{b:02x}");
                    obj.set_markup(&format!("<span foreground='{colour}'><b>{number}</b></span>"));
                } else {
                    obj.set_markup(&format!("<b>{number}</b>"));
                }
            } else {
                self.obj().set_text(&number.to_string());
            }
        }

        fn snapshot_line(&self, snapshot: &gtk::Snapshot, lines: &GutterLines, line: u32) {
            let chunk = self.chunk_at_line.get().and_then(|f| f(line as i32));
            let (y, height) =
                lines.line_yrange(line, sourceview5::GutterRendererAlignmentMode::Cell);
            let (y, height, width) = (y as f32, height as f32, self.obj().width() as f32);
            if let Some(chunk) = chunk.filter(|c| c.start_a != c.end_a) {
                let view = self.obj().view().downcast::<MeldSourceView>();
                let is_current = view.is_ok_and(|v| v.is_current_chunk(&chunk));
                let colours = if is_current { &self.highlights } else { &self.fill_colours };
                let colour = colours.borrow().get(chunk.tag.as_str()).copied();
                fill_rect(snapshot, colour.as_ref(), [0.0, y, width, height]);
            }
            self.parent_snapshot_line(snapshot, lines, line);

            // The borders of the change, above its first and below its last line
            let Some(chunk) = chunk else { return };
            let colour = self.line_colours.borrow().get(chunk.tag.as_str()).copied();
            if i64::from(line) == chunk.start_a {
                fill_rect(snapshot, colour.as_ref(), [0.0, y, width, 1.0]);
            }
            if i64::from(line) == chunk.end_a - 1 {
                fill_rect(snapshot, colour.as_ref(), [0.0, y + height - 1.0, width, 1.0]);
            }
        }
    }

    impl GutterRendererChunkLines {
        fn update_setting(&self, settings: &MeldSettings, key: &str) {
            if key == "style-scheme" {
                // This scheme has pale numbers since version 5 of the library, unlike in Meld.
                if settings.style_scheme().is_some_and(|s| s.id() == "classic") {
                    self.obj().add_css_class(PLAIN);
                } else {
                    self.obj().remove_css_class(PLAIN);
                }
                let (fill, line) = common_theme();
                self.highlights.replace(chunk_highlights(&fill));
                self.fill_colours.replace(fill);
                self.line_colours.replace(line);
            }
        }

        fn disconnect_buffer(&self) {
            if let Some((buffer, handlers)) = self.buffer_handlers.take() {
                handlers.into_iter().for_each(|handler| buffer.disconnect(handler));
            }
        }

        fn connect_buffer(&self) {
            self.disconnect_buffer();
            let Some(buffer) = self.obj().buffer() else { return };
            let weak = self.obj().downgrade();
            let changed = buffer.connect_changed(move |_| {
                if let Some(obj) = weak.upgrade() {
                    obj.imp().update_size();
                }
            });
            // The number of the line with the cursor is bold.  Redrawing the view does not redraw this.
            let weak = self.obj().downgrade();
            let moved = buffer.connect_cursor_position_notify(move |_| {
                if let Some(obj) = weak.upgrade() {
                    obj.queue_draw();
                }
            });
            self.buffer_handlers.replace(Some((buffer.upcast(), [changed, moved])));
            self.update_size();
        }

        fn digits(&self) -> i32 {
            let lines = self.obj().buffer().map_or(0, |b| b.line_count());
            lines.max(99).to_string().len() as i32
        }

        fn update_size(&self) {
            let digits = self.digits();
            if self.num_digits.replace(digits) != digits {
                self.obj().queue_resize();
            }
        }
    }
}

glib::wrapper! {
    pub struct GutterRendererChunkLines(ObjectSubclass<imp::GutterRendererChunkLines>)
        @extends sourceview5::GutterRendererText, sourceview5::GutterRenderer, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl GutterRendererChunkLines {
    pub fn new(chunk_at_line: impl Fn(i32) -> Option<DiffChunk> + 'static) -> Self {
        let renderer: Self = glib::Object::new();
        // The cell of a new object is empty.
        let _ = renderer.imp().chunk_at_line.set(Box::new(chunk_at_line));
        renderer
    }
}
