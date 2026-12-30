// SPDX-FileCopyrightText: 2019 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/actiongutter.py` of Meld 3.24.1.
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

//! The buttons beside changes, to copy or delete them; a port of `meld/actiongutter.py`.

use crate::settings::meld_settings;
use crate::sourceview::{LinePositions, MeldSourceView};
use crate::style::{common_theme, ColourMap};
use crate::ui::gtkutil::{button_style, set_source};
use glib::{Propagation, Properties};
use gtk::cairo::{self, Context};
use gtk::gdk::{self, EventMask};
use gtk::gdk_pixbuf::Pixbuf;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{glib, StateFlags, TextDirection};
use oxymeld_core::i18n::tr;
use oxymeld_core::matchers::myers::{DiffChunk, Tag};
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;

/// What the buttons do, depending on the keys that are held down
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ActionMode {
    #[default]
    Replace,
    Delete,
    Insert,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChunkAction {
    Delete,
    Replace,
    CopyDown,
    CopyUp,
}

type ActionHandler = Rc<dyn Fn(ChunkAction, &DiffChunk)>;

/// Size of the icons in pixels
const ICON_SIZE: i32 = 16;

mod imp {
    use super::*;

    struct Button {
        x: (f64, f64),
        y: (f64, f64),
        chunk: DiffChunk,
    }

    struct Icons {
        replace: Option<Pixbuf>,
        delete: Option<Pixbuf>,
        insert: Option<Pixbuf>,
    }

    #[derive(Properties)]
    #[properties(wrapper_type = super::ActionGutter)]
    pub struct ActionGutter {
        pub mode: Cell<ActionMode>,
        /// Sorted by position
        pub chunks: RefCell<Vec<DiffChunk>>,
        #[property(get, construct_only, builder(TextDirection::Ltr))]
        icon_direction: Cell<TextDirection>,
        /// The view whose changes are displayed
        #[property(get, set = Self::set_source_view, nullable)]
        source_view: RefCell<Option<MeldSourceView>>,
        /// The view into which they can be copied
        #[property(get, set = Self::set_target_view, nullable)]
        target_view: RefCell<Option<MeldSourceView>>,
        pub handler: RefCell<Option<ActionHandler>>,
        editable_handlers: [Cell<Option<glib::SignalHandlerId>>; 2],
        icons: OnceCell<Icons>,
        buttons: RefCell<Vec<Button>>,
        /// The change with the button under the pointer
        pub pointer_chunk: Cell<Option<DiffChunk>>,
        pressed_chunk: Cell<Option<DiffChunk>>,
        motion_controller: OnceCell<gtk::EventControllerMotion>,
        colours: RefCell<(ColourMap, ColourMap)>,
        settings_handler: RefCell<Option<glib::SignalHandlerId>>,
    }

    impl Default for ActionGutter {
        fn default() -> Self {
            ActionGutter {
                mode: Cell::default(),
                chunks: RefCell::default(),
                icon_direction: Cell::new(TextDirection::Ltr),
                source_view: RefCell::default(),
                target_view: RefCell::default(),
                handler: RefCell::default(),
                editable_handlers: Default::default(),
                icons: OnceCell::new(),
                buttons: RefCell::default(),
                pointer_chunk: Cell::default(),
                pressed_chunk: Cell::default(),
                motion_controller: OnceCell::new(),
                colours: RefCell::default(),
                settings_handler: RefCell::default(),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ActionGutter {
        const NAME: &'static str = "ActionGutter";
        type Type = super::ActionGutter;
        type ParentType = gtk::DrawingArea;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("action-gutter");
        }
    }

    #[glib::derived_properties]
    impl ObjectImpl for ActionGutter {
        fn constructed(&self) {
            self.parent_constructed();
            let weak = self.obj().downgrade();
            let motion = gtk::EventControllerMotion::new(&*self.obj());
            motion.set_propagation_phase(gtk::PropagationPhase::Target);
            let update = move |position| {
                if let Some(obj) = weak.upgrade() {
                    obj.imp().update_pointer_chunk(position);
                }
            };
            motion
                .connect_enter(glib::clone!(@strong update => move |_, x, y| update(Some((x, y)))));
            motion.connect_leave(glib::clone!(@strong update => move |_| update(None)));
            motion.connect_motion(move |_, x, y| update(Some((x, y))));
            let _ = self.motion_controller.set(motion);
        }

        fn dispose(&self) {
            if let Some(handler) = self.settings_handler.take() {
                meld_settings().disconnect(handler);
            }
        }
    }

    impl DrawingAreaImpl for ActionGutter {}

    impl WidgetImpl for ActionGutter {
        fn realize(&self) {
            self.obj().set_events(
                EventMask::ENTER_NOTIFY_MASK
                    | EventMask::LEAVE_NOTIFY_MASK
                    | EventMask::POINTER_MOTION_MASK
                    | EventMask::BUTTON_PRESS_MASK
                    | EventMask::BUTTON_RELEASE_MASK
                    | EventMask::SCROLL_MASK,
            );
            self.colours.replace(common_theme());
            if self.settings_handler.borrow().is_none() {
                let weak = self.obj().downgrade();
                let handler = meld_settings().connect_changed(move |_, key| {
                    if let Some(obj) = weak.upgrade().filter(|_| key == "style-scheme") {
                        obj.imp().colours.replace(common_theme());
                    }
                });
                self.settings_handler.replace(Some(handler));
            }
            self.parent_realize();
        }

        fn button_press_event(&self, event: &gdk::EventButton) -> Propagation {
            if let Some(chunk) = self.pointer_chunk.get() {
                self.pressed_chunk.set(Some(chunk));
            }
            self.parent_button_press_event(event)
        }

        fn button_release_event(&self, event: &gdk::EventButton) -> Propagation {
            let pressed = self.pressed_chunk.take();
            if let Some(chunk) = pressed.filter(|_| pressed == self.pointer_chunk.get()) {
                self.activate_chunk(chunk);
            }
            self.parent_button_release_event(event)
        }

        fn draw(&self, context: &Context) -> Propagation {
            let view = self.source_view.borrow().clone();
            if let Some(view) = view.filter(|v| v.is_realized()) {
                // cairo keeps an error itself; there is nothing to do about it here.
                let _ = self.draw_chunks(context, &view);
            }
            Propagation::Proceed
        }
    }

    impl ActionGutter {
        fn set_source_view(&self, view: Option<MeldSourceView>) {
            self.replace_view(&self.source_view, &self.editable_handlers[0], view);
        }

        fn set_target_view(&self, view: Option<MeldSourceView>) {
            self.replace_view(&self.target_view, &self.editable_handlers[1], view);
        }

        fn replace_view(
            &self,
            old: &RefCell<Option<MeldSourceView>>,
            handler: &Cell<Option<glib::SignalHandlerId>>,
            view: Option<MeldSourceView>,
        ) {
            let weak = self.obj().downgrade();
            let new_handler = view.as_ref().map(|view| {
                view.connect_editable_notify(move |_| {
                    if let Some(obj) = weak.upgrade() {
                        obj.queue_draw();
                    }
                })
            });
            let old_view = old.replace(view);
            if let (Some(view), Some(handler)) = (old_view, handler.replace(new_handler)) {
                view.disconnect(handler);
            }
            self.obj().queue_draw();
        }

        fn icon(&self, mode: ActionMode) -> Option<&Pixbuf> {
            let icons = self.icons.get_or_init(|| {
                let theme = gtk::IconTheme::default();
                let load = |name: &str| {
                    let name = format!("meld-change-{name}");
                    let flags = gtk::IconLookupFlags::empty();
                    match theme.as_ref()?.load_icon(&name, ICON_SIZE, flags) {
                        Ok(icon) => icon,
                        Err(error) => {
                            glib::g_critical!("oxymeld", "Icon {name} is not installed: {error}");
                            None
                        }
                    }
                };
                let is_rtl = self.icon_direction.get() == TextDirection::Rtl;
                Icons {
                    replace: load(if is_rtl { "apply-left" } else { "apply-right" }),
                    delete: load("delete"),
                    insert: load("copy"),
                }
            });
            match mode {
                ActionMode::Replace => icons.replace.as_ref(),
                ActionMode::Delete => icons.delete.as_ref(),
                ActionMode::Insert => icons.insert.as_ref(),
            }
        }

        fn update_pointer_chunk(&self, position: Option<(f64, f64)>) {
            let chunk = position.and_then(|(x, y)| {
                let is_inside = |b: &&Button| b.y.0 <= y && y <= b.y.1 && b.x.0 <= x && x <= b.x.1;
                self.buttons.borrow().iter().find(is_inside).map(|b| b.chunk)
            });
            if self.pointer_chunk.replace(chunk) != chunk {
                self.obj().queue_draw();
            }
        }

        fn run_action(&self, action: ChunkAction, chunk: &DiffChunk) {
            let handler = self.handler.borrow().clone();
            if let Some(handler) = handler {
                handler(action, chunk);
            }
        }

        fn activate_chunk(&self, chunk: DiffChunk) {
            match self.classify(&chunk) {
                Some(ActionMode::Replace) => self.run_action(ChunkAction::Replace, &chunk),
                Some(ActionMode::Delete) => self.run_action(ChunkAction::Delete, &chunk),
                Some(ActionMode::Insert) => self.copy_menu(chunk).popup_at_pointer(None),
                None => {}
            }
        }

        fn copy_menu(&self, chunk: DiffChunk) -> gtk::Menu {
            let menu = gtk::Menu::new();
            let entries =
                [(tr("Copy _up"), ChunkAction::CopyUp), (tr("Copy _down"), ChunkAction::CopyDown)];
            for (label, action) in entries {
                let item = gtk::MenuItem::with_mnemonic(&label);
                let weak = self.obj().downgrade();
                item.connect_activate(move |_| {
                    if let Some(obj) = weak.upgrade() {
                        obj.imp().run_action(action, &chunk);
                    }
                });
                menu.append(&item);
            }
            menu.show_all();
            menu
        }

        /// The changes between two positions in the buffer.
        fn chunks_in_range(
            &self,
            view: &MeldSourceView,
            start_y: i32,
            end_y: i32,
        ) -> Vec<DiffChunk> {
            let start_line = i64::from(view.line_num_for_y(start_y));
            let end_line = i64::from(view.line_num_for_y(end_y));
            let chunks = self.chunks.borrow();
            let mut start = chunks.partition_point(|c| c.start_a <= start_line);
            let end = chunks.partition_point(|c| c.start_a <= end_line);
            if start > 0 && start_line <= chunks[start - 1].end_a {
                start -= 1;
            }
            chunks[start..end.max(start)].to_vec()
        }

        fn draw_chunks(
            &self,
            context: &Context,
            view: &MeldSourceView,
        ) -> Result<(), cairo::Error> {
            let obj = self.obj();
            let (width, height) = (obj.allocated_width(), obj.allocated_height());
            let style = obj.style_context();
            gtk::render_background(&style, context, 0.0, 0.0, width.into(), height.into());
            context.save()?;
            context.set_line_width(1.0);

            // Follow the view's position, which has for example messages above it.
            let view_y = view.visible_rect().y();
            let offset = view.translate_coordinates(&*obj, 0, 0).map_or(0, |(_, y)| y) - view_y;
            context.translate(0.0, offset.into());

            let button_x = 1.0;
            let button_width = f64::from(width - 2);
            let mut buttons = Vec::new();
            for chunk in self.chunks_in_range(view, view_y, view_y + height) {
                let y = view.y_for_line_num(chunk.start_a as i32);
                let rect_height = (view.y_for_line_num(chunk.end_a as i32) - y - 1).max(0);
                // Wider than the gutter, so that no vertical lines are visible.
                let (rect_y, rect_height) = (f64::from(y) + 0.5, f64::from(rect_height));
                context.rectangle(-0.5, rect_y, f64::from(width) + 1.0, rect_height);
                {
                    let colours = self.colours.borrow();
                    let tag = chunk.tag.as_str();
                    if chunk.start_a != chunk.end_a {
                        set_source(context, colours.0.get(tag));
                        context.fill_preserve()?;
                        if view.is_current_chunk(&chunk) {
                            set_source(context, colours.0.get("current-chunk-highlight"));
                            context.fill_preserve()?;
                        }
                    }
                    set_source(context, colours.1.get(tag));
                    context.stroke()?;
                }

                let Some(action) = self.classify(&chunk) else { continue };
                let Some(buffer) = view.buffer() else { continue };
                let (y, line_height) = view.line_yrange(&buffer.iter_at_line(chunk.start_a as i32));
                let (button_y, button_height) = (f64::from(y + 1), f64::from(line_height - 2));
                let style = button_style();
                if Some(chunk) == self.pointer_chunk.get() {
                    style.set_state(StateFlags::PRELIGHT);
                }
                let (x, y, w, h) = (button_x, button_y, button_width, button_height);
                gtk::render_background(&style, context, x, y, w, h);
                gtk::render_frame(&style, context, x, y, w, h);
                let top = button_y + f64::from(offset);
                buttons.push(Button { x: (x, x + w), y: (top, top + h), chunk });
                if let Some(icon) = self.icon(action) {
                    let icon_x = x + ((w - f64::from(icon.width())) / 2.0).floor();
                    let icon_y = y + ((h - f64::from(icon.height())) / 2.0).floor();
                    gtk::render_icon(&style, context, icon, icon_x, icon_y);
                }
            }
            self.buttons.replace(buttons);
            context.restore()
        }

        /// What the button of a change does, if it has one.
        fn classify(&self, chunk: &DiffChunk) -> Option<ActionMode> {
            let is_editable = |view: &RefCell<Option<MeldSourceView>>| {
                view.borrow().as_ref().is_some_and(|v| v.is_editable())
            };
            let source_editable = is_editable(&self.source_view);
            let target_editable = is_editable(&self.target_view);
            if !source_editable && !target_editable {
                return None;
            }
            // For the buttons a conflict is not different from other changes.
            let tag = match chunk.tag {
                Tag::Conflict if chunk.start_a == chunk.end_a => Tag::Insert,
                Tag::Conflict if chunk.start_b == chunk.end_b => Tag::Delete,
                Tag::Conflict => Tag::Replace,
                tag => tag,
            };
            if tag == Tag::Insert {
                return None;
            }
            match self.mode.get() {
                _ if !target_editable => Some(ActionMode::Delete),
                ActionMode::Delete if !source_editable => None,
                ActionMode::Insert if tag == Tag::Delete => Some(ActionMode::Replace),
                mode => Some(mode),
            }
        }
    }
}

glib::wrapper! {
    pub struct ActionGutter(ObjectSubclass<imp::ActionGutter>)
        @extends gtk::DrawingArea, gtk::Widget,
        @implements gtk::Buildable;
}

impl ActionGutter {
    pub fn set_action_mode(&self, mode: ActionMode) {
        if self.imp().mode.replace(mode) != mode {
            self.queue_draw();
        }
    }

    /// Set the changes as seen from the source view, sorted by position.
    pub fn set_chunks(&self, chunks: Vec<DiffChunk>) {
        self.imp().chunks.replace(chunks);
        self.imp().pointer_chunk.set(None);
    }

    /// Set what is called when a button is used.
    pub fn set_action_handler(&self, handler: impl Fn(ChunkAction, &DiffChunk) + 'static) {
        self.imp().handler.replace(Some(Rc::new(handler)));
    }
}
