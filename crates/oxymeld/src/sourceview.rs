// SPDX-FileCopyrightText: 2009 Vincent Legoll <vincent.legoll@gmail.com>
// SPDX-FileCopyrightText: 2010-2011, 2013-2019 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/sourceview.py` of Meld 3.24.1.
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

//! Text views that show changes; a port of `meld/sourceview.py`.

use crate::buffer::{BufferPlaces, MeldBuffer};
use crate::misc::{guard, spawn};
use crate::settings::{bind_settings_view, meld_settings, settings, MeldSettings};
use crate::style::{colour_lookup_with_fallback, common_theme, ColourMap, EDITOR_CLASS};
use crate::ui::gtkutil::{fill_rect, is_text_measured};
use glib::translate::*;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, gio, glib};
use oxymeld_core::matchers::myers::DiffChunk;
use sourceview5::prelude::*;
use sourceview5::subclass::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The encodings to try, if the user has set any.
pub fn custom_encoding_candidates() -> Vec<sourceview5::Encoding> {
    let mut candidates = Vec::new();
    for charset in settings().strv("detect-encodings") {
        match sourceview5::Encoding::from_charset(&charset) {
            Some(encoding) => candidates.push(encoding),
            None => glib::g_warning!("oxymeld", "Invalid charset \"{charset}\" skipped"),
        }
    }
    if !candidates.is_empty() {
        candidates.extend(sourceview5::Encoding::default_candidates());
    }
    candidates
}

thread_local!(static LANGUAGES: sourceview5::LanguageManager = sourceview5::LanguageManager::new());

pub fn language_from_file(file: &gio::File) -> Option<sourceview5::Language> {
    let info = file
        .query_info("standard::content-type", gio::FileQueryInfoFlags::NONE, gio::Cancellable::NONE)
        .ok()?;
    let name = file.basename()?;
    LANGUAGES.with(|l| l.guess_language(Some(name), info.content_type().as_deref()))
}

pub fn language_from_mime_type(mime_type: &str) -> Option<sourceview5::Language> {
    let content_type = gio::content_type_from_mime_type(mime_type);
    LANGUAGES.with(|l| l.guess_language(None::<&str>, content_type.as_deref()))
}

/// Positions of lines; the counterpart of `SourceViewHelperMixin`.
pub trait LinePositions: IsA<gtk::TextView> {
    fn y_for_line_num(&self, line: i32) -> i32 {
        let buffer = self.buffer();
        let (y, height) = self.line_yrange(&buffer.start_of_line(line));
        if line >= buffer.line_count() {
            y + height
        } else {
            y
        }
    }

    fn line_num_for_y(&self, y: i32) -> i32 {
        self.line_at_y(y).0.line()
    }
}

impl<T: IsA<gtk::TextView>> LinePositions for T {}

/// The changes that overlap a range of lines.
pub type ChunkIter = Rc<dyn Fn(i32, i32) -> Vec<DiffChunk>>;
pub type ChunkCheck = Rc<dyn Fn(&DiffChunk) -> bool>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnimationType {
    Fill,
    Stroke,
}

pub struct Animation {
    start_mark: gtk::TextMark,
    end_mark: gtk::TextMark,
    start_rgba: gdk::RGBA,
    end_rgba: gdk::RGBA,
    /// In microseconds, like the duration.
    start_time: i64,
    duration: i64,
    kind: AnimationType,
}

/// Draw the part of a change that is visible, below the text: the area with a line above and below.
///
/// The place is given in the coordinates of the text, the colours for the area and the lines.
pub fn draw_change(
    snapshot: &gtk::Snapshot,
    (x, width): (f32, f32),
    (y0, y1): (i32, i32),
    fills: &[Option<&gdk::RGBA>],
    line: Option<&gdk::RGBA>,
) {
    let (y0, height) = (y0 as f32, (y1 - y0).max(1) as f32);
    for colour in fills {
        fill_rect(snapshot, *colour, [x, y0 + 1.0, width, height - 2.0]);
    }
    fill_rect(snapshot, line, [x, y0, width, 1.0]);
    if height > 1.0 {
        fill_rect(snapshot, line, [x, y0 + height - 1.0, width, 1.0]);
    }
}

/// Whether it is too early to draw a long text; it is then drawn a moment later.
///
/// Lines have no height until GtkTextView has measured them.  Where it has not done that yet, very
/// many lines are at the same place, and drawing them takes seconds.
fn draw_later(view: &impl IsA<gtk::TextView>) -> bool {
    const MAX_LINES: i32 = 5000;
    let view: &gtk::TextView = view.upcast_ref();
    if view.buffer().line_count() <= MAX_LINES {
        return false;
    }
    // GTK also draws a part that is not visible.
    let visible = view.visible_rect();
    let margin = visible.height() / 2 + 100;
    let first = view.line_at_y(visible.y() - margin).0.line();
    let last = view.line_at_y(visible.y() + visible.height() + margin).0.line();
    if last - first <= MAX_LINES {
        return false;
    }
    let weak = view.downgrade();
    // Not an idle handler: it would have to wait until all lines are measured.
    glib::timeout_add_local_once(std::time::Duration::from_millis(5), move || {
        if let Some(view) = weak.upgrade() {
            view.queue_draw();
        }
    });
    true
}

mod imp {
    use super::*;
    use glib::subclass::Signal;
    use std::sync::OnceLock;

    #[derive(Default, glib::Properties)]
    #[properties(wrapper_type = super::MeldSourceView)]
    pub struct MeldSourceView {
        /// Named so as not to conflict with the GtkSourceView property
        #[property(get, set)]
        highlight_current_line_local: Cell<bool>,
        /// Replaces the property of GtkSourceView, because Meld draws the numbers itself.
        #[property(get, set = Self::set_show_line_numbers, name = "show-line-numbers")]
        show_line_numbers: Cell<bool>,
        #[property(get, set)]
        wrap_mode_bool: Cell<bool>,
        #[property(get, set)]
        draw_spaces_bool: Cell<bool>,
        #[property(get, set, construct, minimum = 0, maximum = 100, default = 5)]
        overscroll_num_lines: Cell<i32>,

        pub line_renderer: RefCell<Option<sourceview5::GutterRenderer>>,
        pub chunk_iter: RefCell<Option<ChunkIter>>,
        pub current_chunk_check: RefCell<Option<ChunkCheck>>,
        pub syncpoints: RefCell<Vec<Option<gtk::TextMark>>>,
        pub fill_colors: RefCell<Rc<ColourMap>>,
        pub line_colors: RefCell<Rc<ColourMap>>,
        highlight_color: Cell<Option<gdk::RGBA>>,
        syncpoint_color: Cell<Option<gdk::RGBA>>,
        pub animations: RefCell<Vec<Animation>>,
        is_animating: Cell<bool>,
        settings_handler: RefCell<Option<glib::SignalHandlerId>>,
        /// The upper visible line and how far its beginning is above the edge, while GTK measures
        /// the text
        upper_edge: RefCell<Option<(gtk::TextMark, f64)>>,
        scroll_handlers: RefCell<Option<(gtk::Adjustment, [glib::SignalHandlerId; 2])>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MeldSourceView {
        const NAME: &'static str = "MeldSourceView";
        type Type = super::MeldSourceView;
        type ParentType = sourceview5::View;

        fn class_init(class: &mut Self::Class) {
            // The menu key, instead of the menu of GTK
            class.install_action("menu.popup", None, |view, _, _| {
                view.emit_by_name::<()>("show-menu", &[]);
            });
        }
    }

    #[glib::derived_properties]
    impl ObjectImpl for MeldSourceView {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| vec![Signal::builder("show-menu").run_last().build()])
        }

        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.add_css_class(EDITOR_CLASS);
            let buffer = MeldBuffer::default();
            let inline = sourceview5::Tag::new(Some("inline"));
            inline.set_draw_spaces(true);
            buffer.tag_table().add(&inline);
            buffer.tag_table().add(&gtk::TextTag::new(Some("dimmed")));
            obj.set_buffer(Some(&buffer));
            obj.connect_overscroll_num_lines_notify(|view| view.imp().update_overscroll());
            obj.connect_vadjustment_notify(|view| view.imp().watch_scrolling());
        }

        fn dispose(&self) {
            if let Some(handler) = self.settings_handler.take() {
                meld_settings().disconnect(handler);
            }
        }
    }

    impl WidgetImpl for MeldSourceView {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            if !super::draw_later(&*self.obj()) {
                self.parent_snapshot(snapshot);
            }
        }

        fn map(&self) {
            self.parent_map();
            self.update_overscroll();
        }

        fn realize(&self) {
            let obj = self.obj();
            let meld_settings = meld_settings();
            // A view can be realised more than once, but needs to be bound only once.
            let first = self.settings_handler.borrow().is_none();
            if first {
                self.bind();
            }
            obj.set_wrap_mode_bool(obj.wrap_mode() != gtk::WrapMode::None);
            self.update_setting(&meld_settings, "font");
            self.update_setting(&meld_settings, "style-scheme");
            if first {
                let weak = obj.downgrade();
                let handler = meld_settings.connect_changed(move |settings, key| {
                    if let Some(view) = weak.upgrade() {
                        view.imp().update_setting(settings, key);
                    }
                });
                self.settings_handler.replace(Some(handler));
            }
            self.parent_realize();
        }
    }

    impl TextViewImpl for MeldSourceView {
        fn snapshot_layer(&self, layer: gtk::TextViewLayer, snapshot: gtk::Snapshot) {
            if layer == gtk::TextViewLayer::BelowText {
                guard(|| self.draw_below_text(&snapshot));
            }
            self.parent_snapshot_layer(layer, snapshot);
        }

        /// Paste as plain text, i.e. without the tags of the buffer it was copied from.
        fn paste_clipboard(&self) {
            let view = self.obj().clone();
            spawn(async move {
                let Ok(Some(text)) = view.clipboard().read_text_future().await else { return };
                let buffer = view.buffer();
                buffer.begin_user_action();
                buffer.delete_selection(true, view.is_editable());
                buffer.insert_interactive_at_cursor(&text, view.is_editable());
                buffer.end_user_action();
                view.scroll_mark_onscreen(&buffer.get_insert());
            });
        }
    }

    impl ViewImpl for MeldSourceView {
        // Meld uses the keys for something else, also when that is not possible at the moment.
        fn move_lines(&self, _down: bool) {}
        fn move_words(&self, _steps: i32) {}
    }

    impl MeldSourceView {
        fn set_show_line_numbers(&self, show: bool) {
            self.show_line_numbers.set(show);
            let renderer = self.line_renderer.borrow().clone();
            if let Some(renderer) = renderer {
                renderer.set_visible(show);
            }
        }

        fn bind(&self) {
            let obj = self.obj();
            bind_settings_view(
                &*obj,
                &[
                    ("highlight-current-line", "highlight-current-line-local"),
                    ("indent-width", "tab-width"),
                    ("insert-spaces-instead-of-tabs", "insert-spaces-instead-of-tabs"),
                    ("enable-space-drawer", "draw-spaces-bool"),
                    ("wrap-mode", "wrap-mode"),
                    ("show-line-numbers", "show-line-numbers"),
                ],
            );
            obj.bind_property("wrap-mode-bool", &*obj, "wrap-mode")
                .bidirectional()
                .transform_to(|_, wrap: bool| {
                    let mode = unsafe { gtk::WrapMode::from_glib(settings().enum_("wrap-mode")) };
                    Some(match (wrap, mode) {
                        (false, _) => gtk::WrapMode::None,
                        (true, gtk::WrapMode::None) => gtk::WrapMode::Word,
                        (true, mode) => mode,
                    })
                })
                .transform_from(|_, mode: gtk::WrapMode| Some(mode != gtk::WrapMode::None))
                .build();
            obj.bind_property("draw-spaces-bool", &obj.space_drawer(), "enable-matrix")
                .sync_create()
                .build();
        }

        fn update_setting(&self, settings: &MeldSettings, key: &str) {
            let obj = self.obj();
            if key == "font" {
                // GTK applies the style sheet later.
                let weak = obj.downgrade();
                glib::idle_add_local_once(move || {
                    if let Some(view) = weak.upgrade() {
                        view.imp().update_overscroll();
                    }
                });
            } else if key == "style-scheme" {
                let lookup = colour_lookup_with_fallback;
                let highlight = lookup("meld:current-line-highlight", "background");
                self.highlight_color.set(Some(highlight));
                self.syncpoint_color.set(Some(lookup("meld:syncpoint-outline", "foreground")));
                let (fill, line) = common_theme();
                self.fill_colors.replace(Rc::new(fill));
                self.line_colors.replace(Rc::new(line));
                let buffer = obj.meld_buffer();
                buffer.set_style_scheme(settings.style_scheme().as_ref());
                if let Some(tag) = buffer.tag_table().lookup("inline") {
                    tag.set_background_rgba(Some(&lookup("meld:inline", "background")));
                }
                if let Some(tag) = buffer.tag_table().lookup("dimmed") {
                    tag.set_foreground_rgba(Some(&lookup("meld:dimmed", "foreground")));
                }
            }
        }

        /// Keep the position while GTK measures the lines of a long text.
        ///
        /// When it has measured lines above the visible part, it moves the position accordingly, but
        /// raises the upper limit of the adjustment only afterwards.  The position therefore ends
        /// up at the old limit, which is some other part of the text.
        fn watch_scrolling(&self) {
            if let Some((adjustment, handlers)) = self.scroll_handlers.take() {
                handlers.into_iter().for_each(|h| adjustment.disconnect(h));
            }
            let Some(adjustment) = self.obj().vadjustment() else { return };
            let handler = |f: fn(&Self, &gtk::Adjustment)| {
                let weak = self.obj().downgrade();
                move |adjustment: &gtk::Adjustment| {
                    if let Some(obj) = weak.upgrade() {
                        f(obj.imp(), adjustment);
                    }
                }
            };
            let handlers = [
                adjustment.connect_value_changed(handler(Self::remember_upper_edge)),
                adjustment.connect_changed(handler(Self::restore_upper_edge)),
            ];
            self.scroll_handlers.replace(Some((adjustment, handlers)));
        }

        fn remember_upper_edge(&self, adjustment: &gtk::Adjustment) {
            let obj = self.obj();
            if obj.is_position_temporary() {
                return;
            }
            let buffer = obj.meld_buffer();
            let old = self.upper_edge.take();
            if !is_text_measured(&*obj) {
                let (line, y) = obj.line_at_y(adjustment.value() as i32);
                let offset = adjustment.value() - f64::from(y);
                let is_usable =
                    |mark: &gtk::TextMark| mark.buffer().as_ref() == Some(buffer.upcast_ref());
                let mark = match old.map(|(mark, _)| mark).filter(is_usable) {
                    Some(mark) => {
                        buffer.move_mark(&mark, &line);
                        mark
                    }
                    None => buffer.create_mark(None, &line, true),
                };
                self.upper_edge.replace(Some((mark, offset)));
            } else if let Some((mark, _)) = old.filter(|(mark, _)| !mark.is_deleted()) {
                if let Some(buffer) = mark.buffer() {
                    buffer.delete_mark(&mark);
                }
            }
        }

        fn restore_upper_edge(&self, adjustment: &gtk::Adjustment) {
            let obj = self.obj();
            let Some((mark, offset)) = self.upper_edge.borrow().clone() else { return };
            let buffer = obj.meld_buffer();
            if mark.buffer().as_ref() != Some(buffer.upcast_ref()) || obj.is_position_temporary() {
                return;
            }
            let value = f64::from(obj.line_yrange(&buffer.iter_at_mark(&mark)).0) + offset;
            // Setting a value ends an animation, also if it is the same.
            if value != adjustment.value() {
                adjustment.set_value(value);
            }
        }

        fn update_overscroll(&self) {
            let obj = self.obj();
            let margin = obj.overscroll_num_lines() * obj.line_height();
            if obj.bottom_margin() != margin {
                obj.set_bottom_margin(margin);
            }
        }

        fn draw_below_text(&self, snapshot: &gtk::Snapshot) {
            let view = self.obj();
            let buffer = view.meld_buffer();
            // The text is moved below the pixels that are left of its first column.
            let clip = view.visible_rect();
            let clip_end = clip.y() + clip.height();
            let bounds = (view.line_num_for_y(clip.y()), view.line_num_for_y(clip_end));
            let place = (clip.x() as f32, clip.width() as f32);
            let fill_colors = self.fill_colors.borrow().clone();
            let line_colors = self.line_colors.borrow().clone();

            // Paint chunk backgrounds and outlines
            let chunk_iter = self.chunk_iter.borrow().clone();
            let is_current = self.current_chunk_check.borrow().clone();
            for change in chunk_iter.map(|f| f(bounds.0, bounds.1)).unwrap_or_default() {
                let y0 = view.y_for_line_num(change.start_a as i32);
                let y1 = view.y_for_line_num(change.end_a as i32);
                let fill = fill_colors.get(change.tag.as_str());
                let highlight = fill_colors
                    .get("current-chunk-highlight")
                    .filter(|_| is_current.as_ref().is_some_and(|f| f(&change)));
                let line = line_colors.get(change.tag.as_str());
                draw_change(snapshot, place, (y0, y1), &[fill, highlight], line);
            }

            // The space after the last line, if it is visible, has its own background.
            let (end_y, end_height) = view.line_yrange(&buffer.end_iter());
            let end_y = end_y + end_height;
            let height = (clip_end - end_y) as f32;
            let rect = [place.0, end_y as f32, place.1, height];
            fill_rect(snapshot, fill_colors.get("overscroll"), rect);

            // Paint current line highlight
            if view.highlight_current_line_local() && view.has_focus() {
                let (y, height) = view.line_yrange(&buffer.iter_at_mark(&buffer.get_insert()));
                let rect = [place.0, y as f32, place.1, height as f32];
                fill_rect(snapshot, self.highlight_color.get().as_ref(), rect);
            }

            // Draw syncpoint indicator lines
            for mark in self.syncpoints.borrow().iter().flatten() {
                let line = buffer.iter_at_mark(mark).line();
                if bounds.0 <= line && line <= bounds.1 {
                    let y = view.y_for_line_num(line) as f32;
                    let rect = [place.0, y - 1.0, place.1, 2.0];
                    fill_rect(snapshot, self.syncpoint_color.get().as_ref(), rect);
                }
            }

            self.draw_animations(snapshot, &buffer, place);
        }

        /// Draw all animated chunks, and update the states of the animations.
        fn draw_animations(
            &self,
            snapshot: &gtk::Snapshot,
            buffer: &MeldBuffer,
            (x, width): (f32, f32),
        ) {
            let view = self.obj();
            let mut running = Vec::new();
            for c in self.animations.take() {
                let now = glib::monotonic_time();
                let percent = ((now - c.start_time) as f32 / c.duration as f32).min(1.0);
                let mix = |start: f32, end: f32| start + (end - start) * percent;
                let mut y0 = view.line_yrange(&buffer.iter_at_mark(&c.start_mark)).0;
                let y1 = view.line_yrange(&buffer.iter_at_mark(&c.end_mark)).0;
                if y0 == y1 {
                    y0 -= 1;
                }
                let (start, end) = (&c.start_rgba, &c.end_rgba);
                let colour = gdk::RGBA::new(
                    mix(start.red(), end.red()),
                    mix(start.green(), end.green()),
                    mix(start.blue(), end.blue()),
                    mix(start.alpha(), end.alpha()),
                );
                let (y0, y1) = (y0 as f32, y1 as f32);
                match c.kind {
                    AnimationType::Fill => {
                        fill_rect(snapshot, Some(&colour), [x, y0, width, y1 - y0]);
                    }
                    AnimationType::Stroke => {
                        for y in [y0, y1] {
                            fill_rect(snapshot, Some(&colour), [x, y - 0.5, width, 1.0]);
                        }
                    }
                }
                if now <= c.start_time + c.duration {
                    running.push(c);
                } else {
                    buffer.delete_mark(&c.start_mark);
                    buffer.delete_mark(&c.end_mark);
                }
            }
            let is_running = !running.is_empty();
            self.animations.borrow_mut().extend(running);
            if is_running && !self.is_animating.replace(true) {
                view.add_tick_callback(|view, _| {
                    view.queue_draw();
                    let is_running = !view.imp().animations.borrow().is_empty();
                    view.imp().is_animating.set(is_running);
                    if is_running {
                        glib::ControlFlow::Continue
                    } else {
                        glib::ControlFlow::Break
                    }
                });
            }
        }
    }
}

mod commit_imp {
    use super::*;

    #[derive(Default, glib::Properties)]
    #[properties(wrapper_type = super::CommitMessageSourceView)]
    pub struct CommitMessageSourceView {
        #[property(get, set)]
        enable_space_drawer: Cell<bool>,
        bound: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for CommitMessageSourceView {
        const NAME: &'static str = "CommitMessageSourceView";
        type Type = super::CommitMessageSourceView;
        type ParentType = sourceview5::View;
    }

    #[glib::derived_properties]
    impl ObjectImpl for CommitMessageSourceView {}
    impl WidgetImpl for CommitMessageSourceView {
        fn realize(&self) {
            let obj = self.obj();
            if !self.bound.replace(true) {
                bind_settings_view(
                    &*obj,
                    &[
                        ("indent-width", "tab-width"),
                        ("insert-spaces-instead-of-tabs", "insert-spaces-instead-of-tabs"),
                        ("enable-space-drawer", "enable-space-drawer"),
                    ],
                );
                obj.bind_property("enable-space-drawer", &obj.space_drawer(), "enable-matrix")
                    .sync_create()
                    .build();
            }
            self.parent_realize();
        }
    }
    impl TextViewImpl for CommitMessageSourceView {}
    impl ViewImpl for CommitMessageSourceView {}
}

mod map_imp {
    use super::*;

    #[derive(Default, glib::Properties)]
    #[properties(wrapper_type = super::MeldSourceMap)]
    pub struct MeldSourceMap {
        /// Limit the view to a fixed width
        #[property(get, set)]
        compact_view: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MeldSourceMap {
        const NAME: &'static str = "MeldSourceMap";
        type Type = super::MeldSourceMap;
        type ParentType = sourceview5::Map;
    }

    impl TextViewImpl for MeldSourceMap {
        fn snapshot_layer(&self, layer: gtk::TextViewLayer, snapshot: gtk::Snapshot) {
            if layer == gtk::TextViewLayer::BelowText {
                guard(|| self.draw_below_text(&snapshot));
            }
            self.parent_snapshot_layer(layer, snapshot);
        }
    }
    impl ViewImpl for MeldSourceMap {}

    impl MeldSourceMap {
        fn draw_below_text(&self, snapshot: &gtk::Snapshot) {
            let map = self.obj();
            let parent = map.view().and_then(|v| v.downcast::<super::MeldSourceView>().ok());
            let Some(parent) = parent else { return };
            let Some(chunk_iter) = parent.imp().chunk_iter.borrow().clone() else { return };
            let fill_colors = parent.imp().fill_colors.borrow().clone();

            let clip = map.visible_rect();
            let first = map.line_num_for_y(clip.y());
            let last = map.line_num_for_y(clip.y() + clip.height());
            for change in chunk_iter(first, last) {
                if change.start_a == change.end_a {
                    // We don't have room to paint inserts in this widget
                    continue;
                }
                let y0 = map.y_for_line_num(change.start_a as i32) as f32;
                let y1 = map.y_for_line_num(change.end_a as i32) as f32;
                let rect = [clip.x() as f32, y0, clip.width() as f32, (y1 - y0).max(1.0)];
                fill_rect(snapshot, fill_colors.get(change.tag.as_str()), rect);
            }
        }
    }

    #[glib::derived_properties]
    impl ObjectImpl for MeldSourceMap {
        fn constructed(&self) {
            self.parent_constructed();
            self.obj().connect_compact_view_notify(|map| map.queue_resize());
        }
    }
    impl WidgetImpl for MeldSourceMap {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            if !super::draw_later(&*self.obj()) {
                self.parent_snapshot(snapshot);
            }
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            const COMPACT_MODE_WIDTH: i32 = 40;
            if self.compact_view.get() && orientation == gtk::Orientation::Horizontal {
                (COMPACT_MODE_WIDTH, COMPACT_MODE_WIDTH, -1, -1)
            } else {
                self.parent_measure(orientation, for_size)
            }
        }
    }
    crate::subclassable!(MeldSourceMap: sourceview5::Map);
}

glib::wrapper! {
    pub struct MeldSourceView(ObjectSubclass<imp::MeldSourceView>)
        @extends sourceview5::View, gtk::TextView, gtk::Widget,
        @implements gtk::Accessible, gtk::AccessibleText, gtk::Buildable, gtk::ConstraintTarget,
            gtk::Scrollable;
}

glib::wrapper! {
    pub struct CommitMessageSourceView(ObjectSubclass<commit_imp::CommitMessageSourceView>)
        @extends sourceview5::View, gtk::TextView, gtk::Widget,
        @implements gtk::Accessible, gtk::AccessibleText, gtk::Buildable, gtk::ConstraintTarget,
            gtk::Scrollable;
}

glib::wrapper! {
    pub struct MeldSourceMap(ObjectSubclass<map_imp::MeldSourceMap>)
        @extends sourceview5::Map, sourceview5::View, gtk::TextView, gtk::Widget,
        @implements gtk::Accessible, gtk::AccessibleText, gtk::Buildable, gtk::ConstraintTarget,
            gtk::Scrollable;
}

/// Let a buffer have the style scheme of the settings, also when that changes.
pub fn follow_style_scheme(buffer: &sourceview5::Buffer) {
    let settings = meld_settings();
    buffer.set_style_scheme(settings.style_scheme().as_ref());
    let changed = glib::closure_local!(
        #[watch]
        buffer,
        move |settings: MeldSettings, _key: &str| {
            buffer.set_style_scheme(settings.style_scheme().as_ref());
        }
    );
    settings.connect_closure("changed", false, changed);
}

impl MeldSourceView {
    pub fn meld_buffer(&self) -> MeldBuffer {
        self.buffer().downcast().expect("the constructor sets a MeldBuffer")
    }

    /// Whether GTK is just changing the height of the text and has not adapted the adjustment yet.
    pub fn is_position_temporary(&self) -> bool {
        let Some(adjustment) = self.vadjustment() else { return false };
        let buffer = self.buffer();
        let (y, height) = self.line_yrange(&buffer.end_iter());
        f64::from(y + height + self.top_margin() + self.bottom_margin()) > adjustment.upper()
    }

    /// Scroll to a line at once, also if GTK has not measured it and the lines around it yet.
    pub fn jump_to_line(&self, line: i32, y_align: f64) {
        const TAG: &str = "meld-measure";
        let buffer = self.meld_buffer();
        let start = buffer.start_of_line(line);
        let mark = buffer.create_mark(None, &start, true);
        let (Some(horizontal), Some(vertical)) = (self.hadjustment(), self.vadjustment()) else {
            return;
        };
        let x = horizontal.value();
        self.scroll_to_mark(&mark, 0.0, true, 0.0, y_align);
        buffer.delete_mark(&mark);
        // This would only happen after measuring all lines, except if a line has become invalid.
        // The tag changes nothing, but GTK does not know that.
        if buffer.tag_table().lookup(TAG).is_none() {
            buffer.tag_table().add(&gtk::TextTag::builder().name(TAG).scale(1.0).build());
        }
        let mut end = start;
        end.forward_line();
        buffer.apply_tag_by_name(TAG, &start, &end);
        buffer.remove_tag_by_name(TAG, &start, &end);
        // Now it happens when idle, or whenever the view gets its size, also if that is the same.
        self.imp().parent_size_allocate(self.width(), self.height(), self.baseline());
        // GTK has begun to move there slowly, which goes wrong if the heights change meanwhile.
        let y = f64::from(self.line_yrange(&buffer.start_of_line(line)).0);
        vertical.set_value((y - y_align * vertical.page_size()).floor());
        horizontal.set_value(x);
    }

    /// The approximate height of a line.
    pub fn line_height(&self) -> i32 {
        self.create_pango_layout(Some("X")).pixel_size().1
    }

    /// Draw the text again, and what is beside it, which has its own cache.
    pub fn redraw(&self) {
        self.queue_draw();
        for side in [gtk::TextWindowType::Left, gtk::TextWindowType::Right] {
            let gutter = sourceview5::prelude::ViewExt::gutter(self, side);
            let mut child = gutter.first_child();
            while let Some(renderer) = child {
                renderer.queue_draw();
                child = renderer.next_sibling();
            }
        }
    }

    /// Set the functions that tell which changes to draw.
    pub fn set_chunks(&self, iter: ChunkIter, is_current: ChunkCheck) {
        self.imp().chunk_iter.replace(Some(iter));
        self.imp().current_chunk_check.replace(Some(is_current));
    }

    pub fn is_current_chunk(&self, chunk: &DiffChunk) -> bool {
        let check = self.imp().current_chunk_check.borrow().clone();
        check.is_some_and(|f| f(chunk))
    }

    /// Call the function when the user asks for the context menu with the keyboard.
    pub fn connect_show_menu(&self, f: impl Fn(&Self) + 'static) {
        self.connect_local("show-menu", false, move |args| {
            f(&args[0].get().ok()?);
            None
        });
    }

    pub fn set_line_renderer(&self, renderer: &impl IsA<sourceview5::GutterRenderer>) {
        self.imp().line_renderer.replace(Some(renderer.clone().upcast()));
    }

    pub fn set_syncpoints(&self, points: Vec<Option<gtk::TextMark>>) {
        self.imp().syncpoints.replace(points);
    }

    /// Highlight the text between two marks, which are deleted at the end.
    pub fn add_fading_highlight(
        &self,
        marks: (gtk::TextMark, gtk::TextMark),
        colour_name: &str,
        duration: i64,
        kind: AnimationType,
        starting_alpha: f32,
    ) {
        if !self.is_realized() {
            return;
        }
        let c = self.imp().fill_colors.borrow()[colour_name];
        self.imp().animations.borrow_mut().push(Animation {
            start_mark: marks.0,
            end_mark: marks.1,
            start_rgba: gdk::RGBA::new(c.red(), c.green(), c.blue(), starting_alpha),
            end_rgba: gdk::RGBA::new(c.red(), c.green(), c.blue(), 0.0),
            start_time: glib::monotonic_time(),
            duration,
            kind,
        });
    }
}
