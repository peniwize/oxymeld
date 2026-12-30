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

use crate::buffer::BufferPlaces;
use crate::misc::guard;
use crate::settings::meld_settings;
use crate::sourceview::{draw_change, LinePositions, MeldSourceView};
use crate::style::{common_theme, ColourMap};
use crate::ui::gtkutil::popup_menu;
use gtk::gdk::RGBA;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gio, glib, graphene, gsk, TextDirection};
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
const BUTTON_RADIUS: f32 = 5.0;

mod imp {
    use super::*;

    struct Button {
        x: (f32, f32),
        y: (f32, f32),
        chunk: DiffChunk,
    }

    pub struct Views {
        /// The view whose changes are displayed
        pub source: MeldSourceView,
        /// The view into which they can be copied
        pub target: MeldSourceView,
        pub icon_direction: TextDirection,
    }

    #[derive(Default)]
    pub struct ActionGutter {
        pub mode: Cell<ActionMode>,
        /// Sorted by position
        pub chunks: RefCell<Vec<DiffChunk>>,
        pub views: OnceCell<Views>,
        pub handler: RefCell<Option<ActionHandler>>,
        buttons: RefCell<Vec<Button>>,
        /// The change with the button under the pointer
        pub pointer_chunk: Cell<Option<DiffChunk>>,
        pressed_chunk: Cell<Option<DiffChunk>>,
        colours: RefCell<(ColourMap, ColourMap)>,
        settings_handler: RefCell<Option<glib::SignalHandlerId>>,
        /// The change that the open menu is for
        menu_chunk: Cell<Option<DiffChunk>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ActionGutter {
        const NAME: &'static str = "ActionGutter";
        type Type = super::ActionGutter;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("action-gutter");
        }
    }

    impl ObjectImpl for ActionGutter {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.set_width_request(20);
            obj.set_overflow(gtk::Overflow::Hidden);

            let motion = gtk::EventControllerMotion::new();
            let weak = obj.downgrade();
            let update = move |position| {
                if let Some(obj) = weak.upgrade() {
                    obj.imp().update_pointer_chunk(position);
                }
            };
            let enter = update.clone();
            motion.connect_enter(move |_, x, y| enter(Some((x, y))));
            let leave = update.clone();
            motion.connect_leave(move |_| leave(None));
            motion.connect_motion(move |_, x, y| update(Some((x, y))));
            obj.add_controller(motion);

            let click = gtk::GestureClick::new();
            let weak = obj.downgrade();
            click.connect_pressed(move |_, _, x, y| {
                let Some(obj) = weak.upgrade() else { return };
                // With a touch screen there was no movement before.
                obj.imp().update_pointer_chunk(Some((x, y)));
                obj.imp().pressed_chunk.set(obj.imp().pointer_chunk.get());
                obj.queue_draw();
            });
            let weak = obj.downgrade();
            click.connect_released(move |_, _, x, y| {
                let Some(obj) = weak.upgrade() else { return };
                obj.imp().update_pointer_chunk(Some((x, y)));
                let pressed = obj.imp().pressed_chunk.take();
                if let Some(chunk) = pressed.filter(|_| pressed == obj.imp().pointer_chunk.get()) {
                    guard(|| obj.imp().activate_chunk(chunk, (x, y)));
                }
                obj.queue_draw();
            });
            obj.add_controller(click);

            let actions = gio::SimpleActionGroup::new();
            for (name, action) in
                [("copy-up", ChunkAction::CopyUp), ("copy-down", ChunkAction::CopyDown)]
            {
                let entry = gio::SimpleAction::new(name, None);
                let weak = obj.downgrade();
                entry.connect_activate(move |_, _| {
                    let Some(obj) = weak.upgrade() else { return };
                    if let Some(chunk) = obj.imp().menu_chunk.take() {
                        guard(|| obj.imp().run_action(action, &chunk));
                    }
                });
                actions.add_action(&entry);
            }
            obj.insert_action_group("gutter", Some(&actions));

            self.colours.replace(common_theme());
            let weak = obj.downgrade();
            let handler = meld_settings().connect_changed(move |_, key| {
                if let Some(obj) = weak.upgrade().filter(|_| key == "style-scheme") {
                    obj.imp().colours.replace(common_theme());
                    obj.queue_draw();
                }
            });
            self.settings_handler.replace(Some(handler));
        }

        fn dispose(&self) {
            if let Some(handler) = self.settings_handler.take() {
                meld_settings().disconnect(handler);
            }
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for ActionGutter {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            if let Some(views) = self.views.get().filter(|v| v.source.is_realized()) {
                self.draw_chunks(snapshot, &views.source);
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.parent_size_allocate(width, height, baseline);
            // The menu
            if let Some(popover) = self.obj().first_child().and_downcast::<gtk::Popover>() {
                popover.present();
            }
        }
    }

    impl ActionGutter {
        fn icon_name(&self, mode: ActionMode) -> &'static str {
            let direction = self.views.get().map(|v| v.icon_direction);
            match mode {
                ActionMode::Replace if direction == Some(TextDirection::Rtl) => {
                    "meld-change-apply-left"
                }
                ActionMode::Replace => "meld-change-apply-right",
                ActionMode::Delete => "meld-change-delete",
                ActionMode::Insert => "meld-change-copy",
            }
        }

        fn icon(&self, mode: ActionMode) -> gtk::IconPaintable {
            // The theme keeps icons that have been loaded.
            gtk::IconTheme::for_display(&self.obj().display()).lookup_icon(
                self.icon_name(mode),
                &[],
                ICON_SIZE,
                self.obj().scale_factor(),
                TextDirection::Ltr,
                gtk::IconLookupFlags::empty(),
            )
        }

        fn update_pointer_chunk(&self, position: Option<(f64, f64)>) {
            let chunk = position.and_then(|(x, y)| {
                let (x, y) = (x as f32, y as f32);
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

        fn activate_chunk(&self, chunk: DiffChunk, position: (f64, f64)) {
            match self.classify(&chunk) {
                Some(ActionMode::Replace) => self.run_action(ChunkAction::Replace, &chunk),
                Some(ActionMode::Delete) => self.run_action(ChunkAction::Delete, &chunk),
                Some(ActionMode::Insert) => {
                    self.menu_chunk.set(Some(chunk));
                    let menu = gio::Menu::new();
                    menu.append(Some(&tr("Copy _up")), Some("gutter.copy-up"));
                    menu.append(Some(&tr("Copy _down")), Some("gutter.copy-down"));
                    popup_menu(&*self.obj(), &menu, position);
                }
                None => {}
            }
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

        fn draw_chunks(&self, snapshot: &gtk::Snapshot, view: &MeldSourceView) {
            let obj = self.obj();
            let (width, height) = (obj.width() as f32, obj.height());

            // Follow the view's position, which has for example messages above it.
            let view_y = view.visible_rect().y();
            let origin = view.compute_point(&*obj, &graphene::Point::zero());
            let offset = origin.map_or(0.0, |p| p.y().round()) - view_y as f32;
            snapshot.save();
            snapshot.translate(&graphene::Point::new(0.0, offset));

            let text = obj.color();
            let mut buttons = Vec::new();
            for chunk in self.chunks_in_range(view, view_y, view_y + height) {
                let y0 = view.y_for_line_num(chunk.start_a as i32);
                let y1 = view.y_for_line_num(chunk.end_a as i32);
                let colours = self.colours.borrow();
                let tag = chunk.tag.as_str();
                let highlight = colours.0.get("current-chunk-highlight");
                let highlight = highlight.filter(|_| view.is_current_chunk(&chunk));
                let fills = [colours.0.get(tag), highlight];
                draw_change(snapshot, (0.0, width), (y0, y1), &fills, colours.1.get(tag));

                let Some(action) = self.classify(&chunk) else { continue };
                let place = view.buffer().start_of_line(chunk.start_a as i32);
                let (y, line_height) = view.line_yrange(&place);
                let (x, y, w, h) = (1.0, y as f32 + 1.0, width - 2.0, line_height as f32 - 2.0);
                let alpha = match Some(chunk) {
                    c if c == self.pointer_chunk.get() && c == self.pressed_chunk.get() => 0.25,
                    c if c == self.pointer_chunk.get() => 0.12,
                    _ => 0.0,
                };
                if alpha > 0.0 {
                    let area = graphene::Rect::new(x, y, w, h);
                    snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(area, BUTTON_RADIUS));
                    let colour = RGBA::new(text.red(), text.green(), text.blue(), alpha);
                    snapshot.append_color(&colour, &area);
                    snapshot.pop();
                }
                buttons.push(Button { x: (x, x + w), y: (y + offset, y + offset + h), chunk });
                let size = ICON_SIZE as f32;
                let place = (x + ((w - size) / 2.0).floor(), y + ((h - size) / 2.0).floor());
                snapshot.save();
                snapshot.translate(&graphene::Point::new(place.0, place.1));
                self.icon(action).snapshot(snapshot, size.into(), size.into());
                snapshot.restore();
            }
            self.buttons.replace(buttons);
            snapshot.restore();
        }

        /// What the button of a change does, if it has one.
        fn classify(&self, chunk: &DiffChunk) -> Option<ActionMode> {
            let views = self.views.get()?;
            let source_editable = views.source.is_editable();
            let target_editable = views.target.is_editable();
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
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ActionGutter {
    /// The buttons for copying from one view to another.  They point in the given direction.
    pub fn new(
        source: &MeldSourceView,
        target: &MeldSourceView,
        icon_direction: TextDirection,
    ) -> Self {
        let gutter: Self = glib::Object::new();
        for view in [source, target] {
            let weak = gutter.downgrade();
            view.connect_editable_notify(move |_| {
                if let Some(gutter) = weak.upgrade() {
                    gutter.queue_draw();
                }
            });
        }
        let views = imp::Views { source: source.clone(), target: target.clone(), icon_direction };
        // The cell of a new object is empty.
        let _ = gutter.imp().views.set(views);
        gutter
    }

    pub fn set_action_mode(&self, mode: ActionMode) {
        if self.imp().mode.replace(mode) != mode {
            self.queue_draw();
        }
    }

    /// Set the changes as seen from the source view, sorted by position.
    pub fn set_chunks(&self, chunks: Vec<DiffChunk>) {
        self.imp().chunks.replace(chunks);
        self.imp().pointer_chunk.set(None);
        self.queue_draw();
    }

    /// Set what is called when a button is used.
    pub fn set_action_handler(&self, handler: impl Fn(ChunkAction, &DiffChunk) + 'static) {
        self.imp().handler.replace(Some(Rc::new(handler)));
    }
}
