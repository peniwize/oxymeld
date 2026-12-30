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

use crate::buffer::MeldBuffer;
use crate::settings::{bind_settings_view, meld_settings, settings, MeldSettings};
use crate::style::{colour_lookup_with_fallback, common_theme, ColourMap};
use crate::template::guard;
use crate::ui::gtkutil::{is_text_measured, override_font, set_source};
use glib::translate::*;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{cairo, ffi, gdk, gio, glib, pango};
use oxymeld_core::matchers::myers::DiffChunk;
use sourceview4::prelude::{BufferExt as _, GutterRendererExt as _, LanguageManagerExt as _};
use sourceview4::prelude::{MapExt as _, ViewExt as _};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The encodings to try, if the user has set any.
pub fn custom_encoding_candidates() -> Vec<sourceview4::Encoding> {
    let mut candidates = Vec::new();
    for charset in settings().strv("detect-encodings") {
        match sourceview4::Encoding::from_charset(&charset) {
            Some(encoding) => candidates.push(encoding),
            None => glib::g_warning!("oxymeld", "Invalid charset \"{charset}\" skipped"),
        }
    }
    if !candidates.is_empty() {
        candidates.extend(sourceview4::Encoding::default_candidates());
    }
    candidates
}

thread_local!(static LANGUAGES: sourceview4::LanguageManager = sourceview4::LanguageManager::new());

pub fn language_from_file(file: &gio::File) -> Option<sourceview4::Language> {
    let info = file
        .query_info("standard::content-type", gio::FileQueryInfoFlags::NONE, gio::Cancellable::NONE)
        .ok()?;
    let name = file.basename()?;
    LANGUAGES.with(|l| l.guess_language(Some(name), info.content_type().as_deref()))
}

pub fn language_from_mime_type(mime_type: &str) -> Option<sourceview4::Language> {
    let content_type = gio::content_type_from_mime_type(mime_type);
    LANGUAGES.with(|l| l.guess_language(None::<&str>, content_type.as_deref()))
}

/// Positions of lines; the counterpart of `SourceViewHelperMixin`.
pub trait LinePositions: IsA<gtk::TextView> {
    fn y_for_line_num(&self, line: i32) -> i32 {
        let Some(buffer) = self.buffer() else { return 0 };
        let (y, height) = self.line_yrange(&buffer.iter_at_line(line));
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

/// Whether it is too early to draw a long text; it is then drawn a moment later.
///
/// Lines have no height until GtkTextView has measured them.  Where it has not done that yet, very
/// many lines are at the same place, and drawing them takes seconds.
fn draw_later(view: &impl IsA<gtk::TextView>) -> bool {
    const MAX_LINES: i32 = 5000;
    let view: &gtk::TextView = view.upcast_ref();
    if view.buffer().is_none_or(|b| b.line_count() <= MAX_LINES) {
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

        pub line_renderer: RefCell<Option<sourceview4::GutterRenderer>>,
        pub chunk_iter: RefCell<Option<ChunkIter>>,
        pub current_chunk_check: RefCell<Option<ChunkCheck>>,
        pub syncpoints: RefCell<Vec<Option<gtk::TextMark>>>,
        pub fill_colors: RefCell<Rc<ColourMap>>,
        pub line_colors: RefCell<Rc<ColourMap>>,
        highlight_color: Cell<Option<gdk::RGBA>>,
        syncpoint_color: Cell<Option<gdk::RGBA>>,
        pub animations: RefCell<Vec<Animation>>,
        animation_source: RefCell<Option<glib::SourceId>>,
        line_height: Cell<Option<i32>>,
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
        type ParentType = sourceview4::View;

        fn class_init(class: &mut Self::Class) {
            crate::subclass::keep_style_path::<Self>(class);
            let class = class as *mut _ as *mut ffi::GtkTextViewClass;
            unsafe {
                (*class).draw_layer = Some(draw_layer);
                (*class).paste_clipboard = Some(paste_clipboard);
            }
            remove_key_bindings();
        }
    }

    /// Remove key bindings of GTK that Meld uses for something else.
    fn remove_key_bindings() {
        use gdk::keys::constants as key;
        const CONTROL: gdk::ModifierType = gdk::ModifierType::CONTROL_MASK;
        const SHIFT: gdk::ModifierType = gdk::ModifierType::SHIFT_MASK;
        const ALT: gdk::ModifierType = gdk::ModifierType::MOD1_MASK;
        let entries = [
            // The undo mechanism
            (key::z, CONTROL),
            (key::z, CONTROL | SHIFT),
            // Line movement with Alt+Up/Down
            (key::Up, ALT),
            (key::KP_Up, ALT),
            (key::KP_Up, ALT | SHIFT),
            (key::Down, ALT),
            (key::KP_Down, ALT),
            (key::KP_Down, ALT | SHIFT),
            // ...and Alt+Left/Right
            (key::Left, ALT),
            (key::KP_Left, ALT),
            (key::Right, ALT),
            (key::KP_Right, ALT),
            // ...and Ctrl+Page Up/Down
            (key::Page_Up, CONTROL),
            (key::KP_Page_Up, CONTROL),
            (key::Page_Down, CONTROL),
            (key::KP_Page_Down, CONTROL),
        ];
        // Most bindings are of GtkSourceView, but Page Up/Down are of GtkTextView.
        for name in ["GtkSourceView", "GtkTextView"] {
            unsafe {
                let set = ffi::gtk_binding_set_find(name.to_glib_none().0);
                if !set.is_null() {
                    for (key, modifiers) in &entries {
                        ffi::gtk_binding_entry_remove(set, **key, modifiers.into_glib());
                    }
                }
            }
        }
    }

    unsafe extern "C" fn draw_layer(
        view: *mut ffi::GtkTextView,
        layer: ffi::GtkTextViewLayer,
        context: *mut cairo::ffi::cairo_t,
    ) {
        let imp = (*(view as *mut <MeldSourceView as ObjectSubclass>::Instance)).imp();
        if layer == ffi::GTK_TEXT_VIEW_LAYER_BELOW_TEXT {
            guard(|| imp.draw_below_text(&from_glib_none(context)));
        }
        let parent = MeldSourceView::type_data().as_ref().parent_class();
        if let Some(f) = (*(parent as *mut ffi::GtkTextViewClass)).draw_layer {
            f(view, layer, context);
        }
    }

    /// Paste as plain text, i.e. without the tags of the buffer it was copied from.
    unsafe extern "C" fn paste_clipboard(view: *mut ffi::GtkTextView) {
        let view: Borrowed<gtk::TextView> = from_glib_borrow(view);
        let weak = view.downgrade();
        view.clipboard(&gdk::SELECTION_CLIPBOARD).request_text(move |clipboard, text| {
            let (Some(view), Some(text)) = (weak.upgrade(), text.filter(|t| !t.is_empty())) else {
                return;
            };
            clipboard.set_text(text);
            if let Some(buffer) = view.buffer() {
                buffer.paste_clipboard(clipboard, None, view.is_editable());
            }
        });
    }

    #[glib::derived_properties]
    impl ObjectImpl for MeldSourceView {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.drag_dest_add_uri_targets();
            let buffer = MeldBuffer::default();
            if let Some(table) = buffer.tag_table() {
                let inline = sourceview4::Tag::new(Some("inline"));
                inline.set_property("draw-spaces", true);
                table.add(&inline);
                table.add(&gtk::TextTag::new(Some("dimmed")));
            }
            obj.set_buffer(Some(&buffer));
            obj.connect_overscroll_num_lines_notify(|view| {
                view.set_bottom_margin(view.overscroll_num_lines() * view.line_height());
            });
            obj.connect_vadjustment_notify(|view| view.imp().watch_scrolling());
        }

        fn dispose(&self) {
            if let Some(handler) = self.settings_handler.take() {
                meld_settings().disconnect(handler);
            }
        }
    }

    impl WidgetImpl for MeldSourceView {
        fn draw(&self, context: &cairo::Context) -> glib::Propagation {
            if super::draw_later(&*self.obj()) {
                return glib::Propagation::Proceed;
            }
            self.parent_draw(context)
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

        fn unrealize(&self) {
            if let Some(source) = self.animation_source.take() {
                source.remove();
            }
            self.parent_unrealize();
        }
    }

    impl ContainerImpl for MeldSourceView {}
    crate::subclassable!(MeldSourceView: sourceview4::View, gtk::TextView);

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
            if let Some(drawer) = obj.space_drawer() {
                obj.bind_property("draw-spaces-bool", &drawer, "enable-matrix")
                    .sync_create()
                    .build();
            }
        }

        fn update_setting(&self, settings: &MeldSettings, key: &str) {
            let obj = self.obj();
            if key == "font" {
                override_font(&*obj, &settings.font());
                self.line_height.set(None);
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
                if let Some(table) = buffer.tag_table() {
                    if let Some(tag) = table.lookup("inline") {
                        tag.set_background_rgba(Some(&lookup("meld:inline", "background")));
                    }
                    if let Some(tag) = table.lookup("dimmed") {
                        tag.set_foreground_rgba(Some(&lookup("meld:dimmed", "foreground")));
                    }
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
                        Some(mark)
                    }
                    None => buffer.create_mark(None, &line, true),
                };
                self.upper_edge.replace(mark.map(|mark| (mark, offset)));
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

        pub fn line_height(&self) -> i32 {
            self.line_height.get().unwrap_or_else(|| {
                let layout = pango::Layout::new(&self.obj().pango_context());
                layout.set_text("X");
                let height = layout.pixel_size().1;
                self.line_height.set(Some(height));
                height
            })
        }

        fn draw_below_text(&self, context: &cairo::Context) -> Result<(), cairo::Error> {
            let view = self.obj();
            let buffer = view.meld_buffer();
            context.save()?;
            context.set_line_width(1.0);

            let clip = context.clip_rectangle().unwrap_or(gdk::Rectangle::new(0, 0, 0, 0));
            let clip_end = clip.y() + clip.height();
            let bounds = (view.line_num_for_y(clip.y()), view.line_num_for_y(clip_end));
            let x = f64::from(clip.x()) - 0.5;
            let width = f64::from(clip.width() + 1);
            let fill_colors = self.fill_colors.borrow().clone();
            let line_colors = self.line_colors.borrow().clone();

            // Paint chunk backgrounds and outlines
            let chunk_iter = self.chunk_iter.borrow().clone();
            let is_current = self.current_chunk_check.borrow().clone();
            for change in chunk_iter.map(|f| f(bounds.0, bounds.1)).unwrap_or_default() {
                let y0 = view.y_for_line_num(change.start_a as i32);
                let y1 = view.y_for_line_num(change.end_a as i32);
                let height = (y1 - y0 - 1).max(0);
                context.rectangle(x, f64::from(y0) + 0.5, width, f64::from(height));
                if change.start_a != change.end_a {
                    set_source(context, fill_colors.get(change.tag.as_str()));
                    context.fill_preserve()?;
                    if is_current.as_ref().is_some_and(|f| f(&change)) {
                        set_source(context, fill_colors.get("current-chunk-highlight"));
                        context.fill_preserve()?;
                    }
                }
                set_source(context, line_colors.get(change.tag.as_str()));
                context.stroke()?;
            }

            // The space after the last line, if it is visible, has its own background.
            let (end_y, end_height) = view.line_yrange(&buffer.end_iter());
            let end_y = end_y + end_height;
            let visible_bottom_margin = clip_end - end_y;
            if visible_bottom_margin > 0 {
                let height = f64::from(visible_bottom_margin);
                context.rectangle(x + 1.0, f64::from(end_y), width - 1.0, height);
                set_source(context, fill_colors.get("overscroll"));
                context.fill()?;
            }

            // Paint current line highlight
            if view.highlight_current_line_local() && view.is_focus() {
                if let (Some(mark), Some(colour)) =
                    (buffer.get_insert(), self.highlight_color.get())
                {
                    let (y, height) = view.line_yrange(&buffer.iter_at_mark(&mark));
                    context.rectangle(x, f64::from(y), width, f64::from(height));
                    set_source(context, Some(&colour));
                    context.fill()?;
                }
            }

            // Draw syncpoint indicator lines
            for mark in self.syncpoints.borrow().iter().flatten() {
                let line = buffer.iter_at_mark(mark).line();
                if let Some(colour) = self.syncpoint_color.get() {
                    if bounds.0 <= line && line <= bounds.1 {
                        let y = view.y_for_line_num(line);
                        context.rectangle(x, f64::from(y) - 0.5, width, 1.0);
                        set_source(context, Some(&colour));
                        context.stroke()?;
                    }
                }
            }

            self.draw_animations(context, &buffer, x, width)?;
            context.restore()
        }

        /// Draw all animated chunks, and update the states of the animations.
        fn draw_animations(
            &self,
            context: &cairo::Context,
            buffer: &MeldBuffer,
            x: f64,
            width: f64,
        ) -> Result<(), cairo::Error> {
            let view = self.obj();
            let mut running = Vec::new();
            for c in self.animations.take() {
                let now = glib::monotonic_time();
                let percent = ((now - c.start_time) as f64 / c.duration as f64).min(1.0);
                let mix = |start: f64, end: f64| start + (end - start) * percent;
                let mut y0 = view.line_yrange(&buffer.iter_at_mark(&c.start_mark)).0;
                let y1 = view.line_yrange(&buffer.iter_at_mark(&c.end_mark)).0;
                if y0 == y1 {
                    y0 -= 1;
                }
                let (start, end) = (&c.start_rgba, &c.end_rgba);
                context.set_source_rgba(
                    mix(start.red(), end.red()),
                    mix(start.green(), end.green()),
                    mix(start.blue(), end.blue()),
                    mix(start.alpha(), end.alpha()),
                );
                context.rectangle(x, f64::from(y0), width, f64::from(y1 - y0));
                match c.kind {
                    AnimationType::Stroke => context.stroke()?,
                    AnimationType::Fill => context.fill()?,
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
            let has_source = self.animation_source.borrow().is_some();
            if is_running && !has_source {
                let weak = view.downgrade();
                let source = glib::idle_add_local(move || match weak.upgrade() {
                    Some(view) => {
                        view.queue_draw();
                        glib::ControlFlow::Continue
                    }
                    None => glib::ControlFlow::Break,
                });
                self.animation_source.replace(Some(source));
            } else if !is_running && has_source {
                if let Some(source) = self.animation_source.take() {
                    source.remove();
                }
            }
            Ok(())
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
        type ParentType = sourceview4::View;

        fn class_init(class: &mut Self::Class) {
            crate::subclass::keep_style_path::<Self>(class);
        }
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
                if let Some(drawer) = obj.space_drawer() {
                    obj.bind_property("enable-space-drawer", &drawer, "enable-matrix")
                        .sync_create()
                        .build();
                }
            }
            self.parent_realize();
        }
    }
    impl ContainerImpl for CommitMessageSourceView {}
    crate::subclassable!(CommitMessageSourceView: sourceview4::View, gtk::TextView);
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
        type ParentType = sourceview4::Map;

        fn class_init(class: &mut Self::Class) {
            crate::subclass::keep_style_path::<Self>(class);
            let class = class as *mut _ as *mut ffi::GtkTextViewClass;
            unsafe { (*class).draw_layer = Some(map_draw_layer) };
        }
    }

    unsafe extern "C" fn map_draw_layer(
        view: *mut ffi::GtkTextView,
        layer: ffi::GtkTextViewLayer,
        context: *mut cairo::ffi::cairo_t,
    ) {
        let imp = (*(view as *mut <MeldSourceMap as ObjectSubclass>::Instance)).imp();
        if layer == ffi::GTK_TEXT_VIEW_LAYER_BELOW_TEXT {
            guard(|| imp.draw_below_text(&from_glib_none(context)));
        }
        let parent = MeldSourceMap::type_data().as_ref().parent_class();
        if let Some(f) = (*(parent as *mut ffi::GtkTextViewClass)).draw_layer {
            f(view, layer, context);
        }
    }

    impl MeldSourceMap {
        fn draw_below_text(&self, context: &cairo::Context) -> Result<(), cairo::Error> {
            let map = self.obj();
            let parent = map.view().and_then(|v| v.downcast::<super::MeldSourceView>().ok());
            let Some(parent) = parent else { return Ok(()) };
            let Some(chunk_iter) = parent.imp().chunk_iter.borrow().clone() else { return Ok(()) };
            let fill_colors = parent.imp().fill_colors.borrow().clone();

            context.save()?;
            context.set_line_width(1.0);
            let clip = context.clip_rectangle().unwrap_or(gdk::Rectangle::new(0, 0, 0, 0));
            let x = f64::from(clip.x()) - 0.5;
            let width = f64::from(clip.width() + 1);
            let first = map.line_num_for_y(clip.y());
            let last = map.line_num_for_y(clip.y() + clip.height());
            for change in chunk_iter(first, last) {
                if change.start_a == change.end_a {
                    // We don't have room to paint inserts in this widget
                    continue;
                }
                let y0 = map.y_for_line_num(change.start_a as i32);
                let y1 = map.y_for_line_num(change.end_a as i32);
                let height = (y1 - y0 - 1).max(0);
                context.rectangle(x, f64::from(y0) + 0.5, width, f64::from(height));
                if let Some(colour) = fill_colors.get(change.tag.as_str()) {
                    set_source(context, Some(colour));
                }
                context.fill()?;
            }
            context.restore()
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
        fn draw(&self, context: &gtk::cairo::Context) -> glib::Propagation {
            if super::draw_later(&*self.obj()) {
                return glib::Propagation::Proceed;
            }
            self.parent_draw(context)
        }

        fn preferred_width(&self) -> (i32, i32) {
            const COMPACT_MODE_WIDTH: i32 = 40;
            if self.compact_view.get() {
                (COMPACT_MODE_WIDTH, COMPACT_MODE_WIDTH)
            } else {
                self.parent_preferred_width()
            }
        }
    }
    impl ContainerImpl for MeldSourceMap {}
    crate::subclassable!(MeldSourceMap: sourceview4::Map, sourceview4::View, gtk::TextView);
}

glib::wrapper! {
    pub struct MeldSourceView(ObjectSubclass<imp::MeldSourceView>)
        @extends sourceview4::View, gtk::TextView, gtk::Container, gtk::Widget,
        @implements gtk::Buildable, gtk::Scrollable;
}

glib::wrapper! {
    pub struct CommitMessageSourceView(ObjectSubclass<commit_imp::CommitMessageSourceView>)
        @extends sourceview4::View, gtk::TextView, gtk::Container, gtk::Widget,
        @implements gtk::Buildable, gtk::Scrollable;
}

glib::wrapper! {
    pub struct MeldSourceMap(ObjectSubclass<map_imp::MeldSourceMap>)
        @extends sourceview4::Map, sourceview4::View, gtk::TextView, gtk::Container, gtk::Widget,
        @implements gtk::Buildable, gtk::Scrollable;
}

impl MeldSourceView {
    pub fn meld_buffer(&self) -> MeldBuffer {
        self.buffer().and_downcast().expect("the constructor sets a MeldBuffer")
    }

    /// Whether GTK is just changing the height of the text and has not adapted the adjustment yet.
    pub fn is_position_temporary(&self) -> bool {
        let Some((buffer, adjustment)) = self.buffer().zip(self.vadjustment()) else {
            return false;
        };
        let (y, height) = self.line_yrange(&buffer.end_iter());
        f64::from(y + height + self.top_margin() + self.bottom_margin()) > adjustment.upper()
    }

    /// Scroll to a line at once, also if GTK has not measured it and the lines around it yet.
    pub fn jump_to_line(&self, line: i32, y_align: f64) {
        const TAG: &str = "meld-measure";
        let buffer = self.meld_buffer();
        let start = buffer.iter_at_line(line);
        let Some(mark) = buffer.create_mark(None, &start, true) else { return };
        let (Some(horizontal), Some(vertical)) = (self.hadjustment(), self.vadjustment()) else {
            return;
        };
        let x = horizontal.value();
        self.scroll_to_mark(&mark, 0.0, true, 0.0, y_align);
        buffer.delete_mark(&mark);
        // This would only happen after measuring all lines, except if a line has become invalid.
        // The tag changes nothing, but GTK does not know that.
        if let Some(table) = buffer.tag_table().filter(|t| t.lookup(TAG).is_none()) {
            table.add(&gtk::TextTag::builder().name(TAG).scale(1.0).build());
        }
        let mut end = start;
        end.forward_line();
        buffer.apply_tag_by_name(TAG, &start, &end);
        buffer.remove_tag_by_name(TAG, &start, &end);
        // Now it happens when idle, or whenever the view gets its size, also if that is the same.
        self.imp().parent_size_allocate(&self.allocation());
        // GTK has begun to move there slowly, which goes wrong if the heights change meanwhile.
        let y = f64::from(self.line_yrange(&buffer.iter_at_line(line)).0);
        vertical.set_value((y - y_align * vertical.page_size()).floor());
        horizontal.set_value(x);
    }

    /// The approximate height of a line.
    pub fn line_height(&self) -> i32 {
        self.imp().line_height()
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

    pub fn set_line_renderer(&self, renderer: &impl IsA<sourceview4::GutterRenderer>) {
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
        starting_alpha: f64,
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
