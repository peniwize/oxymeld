// SPDX-FileCopyrightText: 2014 Marco Brito <bcaza@null.net>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/diffgrid.py` of Meld 3.24.1.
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

//! The layout of the panes, with handles to change their widths; a port of `meld/diffgrid.py`.

use glib::Propagation;
use gtk::cairo::Context;
use gtk::gdk::{self, EventMask};
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{glib, Allocation};
use std::cell::{Cell, RefCell};

const COLUMNS: usize = 10;
const ROWS: usize = 4;
/// `gtk_render_handle` pays no attention to the orientation, so the width is limited.
const HANDLE_WIDTH: f64 = 10.0;

#[derive(Default)]
struct Handle {
    window: RefCell<Option<gdk::Window>>,
    /// Position and size of the window
    area: Cell<(i32, i32, i32, i32)>,
    is_prelit: Cell<bool>,
    /// Between 0 and 1
    position: Cell<f64>,
    /// The width of all panes, and the offset of this handle
    transform: Cell<(f64, f64)>,
}

impl Handle {
    fn position(&self, width: f64, offset: f64) -> f64 {
        self.transform.set((width, offset));
        self.position.get() * width + offset
    }

    fn set_position(&self, position: f64) {
        let (width, offset) = self.transform.get();
        // The original fails here if there is no room for panes.
        if width > 0.0 {
            self.position.set((position - offset) / width);
        }
    }

    fn realize(&self, widget: &gtk::Widget) {
        let attributes = gdk::WindowAttr {
            window_type: gdk::WindowType::Child,
            x: Some(-1),
            y: Some(-1),
            width: 1,
            height: 1,
            wclass: gdk::WindowWindowClass::InputOutput,
            event_mask: widget.events()
                | EventMask::BUTTON_PRESS_MASK
                | EventMask::BUTTON_RELEASE_MASK
                | EventMask::ENTER_NOTIFY_MASK
                | EventMask::LEAVE_NOTIFY_MASK
                | EventMask::POINTER_MOTION_MASK,
            cursor: gdk::Cursor::from_name(&widget.display(), "col-resize"),
            ..Default::default()
        };
        let window = gdk::Window::new(widget.parent_window().as_ref(), &attributes);
        widget.register_window(&window);
        self.window.replace(Some(window));
    }

    fn unrealize(&self, widget: &gtk::Widget) {
        if let Some(window) = self.window.take() {
            widget.unregister_window(&window);
            window.destroy();
            // Destroying a window gives up the reference as well.
            std::mem::forget(window);
        }
    }

    fn set_visible(&self, visible: bool) {
        if let Some(window) = &*self.window.borrow() {
            if visible {
                window.show();
            } else {
                window.hide();
            }
        }
    }

    fn move_resize(&self, x: i32, y: i32, width: i32, height: i32) {
        if let Some(window) = &*self.window.borrow() {
            window.move_resize(x, y, width, height);
        }
        self.area.set((x, y, width, height));
    }

    fn set_prelight(&self, widget: &gtk::Widget, is_prelit: bool) {
        self.is_prelit.set(is_prelit);
        let (x, y, width, height) = self.area.get();
        widget.queue_draw_area(x, y, width, height);
    }

    fn draw(&self, widget: &gtk::Widget, context: &Context) {
        const PADDING: i32 = 5;
        let allocation = widget.allocation();
        let (x, y, width, height) = self.area.get();
        let x = f64::from(x - allocation.x() + PADDING);
        let y = f64::from(y - allocation.y() + PADDING);
        let (width, height) = (width - 2 * PADDING, height - 2 * PADDING);
        let window = self.window.borrow().clone();
        let Some(window) = window.filter(|_| width > 0 && height > 0) else { return };
        if !gtk::cairo_should_draw_window(context, &window) {
            return;
        }
        let style = widget.style_context();
        let mut state = style.state();
        state.set(
            gtk::StateFlags::SELECTED,
            state.contains(gtk::StateFlags::SELECTED) || widget.is_focus(),
        );
        state.set(
            gtk::StateFlags::PRELIGHT,
            state.contains(gtk::StateFlags::PRELIGHT) || self.is_prelit.get(),
        );
        style.save();
        style.set_state(state);
        style.add_class("pane-separator");
        style.add_class("vertical");
        let centre = x + f64::from(width) / 2.0;
        let height = f64::from(height);
        if crate::ui::gtkutil::background_color(&style, state).alpha() > 0.0 {
            let left = centre - HANDLE_WIDTH / 2.0;
            gtk::render_handle(&style, context, left, y, HANDLE_WIDTH, height);
        } else {
            gtk::render_line(&style, context, centre, y, centre, y + height);
        }
        style.restore();
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct DiffGrid {
        in_drag: Cell<bool>,
        drag_pos: Cell<f64>,
        /// The handle that was moved last
        drag_handle: Cell<Option<usize>>,
        handles: [Handle; 2],
    }

    #[glib::object_subclass]
    impl ObjectSubclass for DiffGrid {
        const NAME: &'static str = "DiffGrid";
        type Type = super::DiffGrid;
        type ParentType = gtk::Grid;

        fn class_init(class: &mut Self::Class) {
            crate::subclass::keep_style_path::<Self>(class);
        }
    }

    impl ObjectImpl for DiffGrid {}
    impl ContainerImpl for DiffGrid {}
    crate::subclassable!(DiffGrid: gtk::Grid);

    impl WidgetImpl for DiffGrid {
        fn realize(&self) {
            self.parent_realize();
            for handle in &self.handles {
                handle.realize(self.obj().upcast_ref());
            }
        }

        fn unrealize(&self) {
            for handle in &self.handles {
                handle.unrealize(self.obj().upcast_ref());
            }
            self.parent_unrealize();
        }

        fn map(&self) {
            self.parent_map();
            for (handle, column) in self.handles.iter().zip([2, 6]) {
                let link = self.obj().child_at(column, 0);
                handle.set_visible(link.is_some_and(|l| l.get_visible()));
            }
        }

        fn unmap(&self) {
            for handle in &self.handles {
                handle.set_visible(false);
            }
            self.parent_unmap();
        }

        fn enter_notify_event(&self, event: &gdk::EventCrossing) -> Propagation {
            if let Some(index) = self.handle_at(event.window()) {
                self.handles[index].set_prelight(self.obj().upcast_ref(), true);
            }
            Propagation::Proceed
        }

        fn leave_notify_event(&self, event: &gdk::EventCrossing) -> Propagation {
            if let Some(index) = self.handle_at(event.window()).filter(|_| !self.in_drag.get()) {
                self.handles[index].set_prelight(self.obj().upcast_ref(), false);
            }
            Propagation::Proceed
        }

        fn button_press_event(&self, event: &gdk::EventButton) -> Propagation {
            // Like the original, this accepts the right button too (3 & 1 is not 0).
            if event.button() & 1 == 0 {
                return Propagation::Proceed;
            }
            self.drag_pos.set(event.position().0);
            self.in_drag.set(true);
            Propagation::Stop
        }

        fn button_release_event(&self, event: &gdk::EventButton) -> Propagation {
            if event.button() & 1 == 0 {
                return Propagation::Proceed;
            }
            self.in_drag.set(false);
            Propagation::Stop
        }

        fn motion_notify_event(&self, event: &gdk::EventMotion) -> Propagation {
            if !event.state().contains(gdk::ModifierType::BUTTON1_MASK) {
                return Propagation::Proceed;
            }
            let window = event.window();
            let Some(index) = self.handle_at(window.clone()) else { return Propagation::Proceed };
            let x = window.map_or(0, |w| w.position().0);
            let position = f64::from(x) + event.position().0 - self.drag_pos.get();
            self.handles[index].set_position(position.round_ties_even());
            self.drag_handle.set(Some(index));
            self.obj().queue_resize_no_redraw();
            Propagation::Stop
        }

        /// Places the children itself, since the grid would allocate them a second time.
        fn size_allocate(&self, allocation: &Allocation) {
            let obj = self.obj();
            obj.set_allocation(allocation);
            let (w, rows) = self.minimum_sizes();
            let (x, y) = (allocation.x(), allocation.y());
            let (width, height) = (allocation.width(), allocation.height());
            // Row 1 gets the space that is left.
            let y_rows =
                [y, y + rows[0], y + height - rows[2] - rows[3], y + height - rows[3], y + height];
            let x_max = x + width - w[9];
            let separators = [w[1] + w[2] + w[3], w[5] + w[6] + w[7]];
            let [pos1, pos2] = self.positions(x, x_max, separators, [w[0], w[4], w[8]]);
            let panes = [pos1 - x, pos2 - pos1 - separators[0], x_max - pos2 - separators[1]];
            let widths = [panes[0], w[1], w[2], w[3], panes[1], w[5], w[6], w[7], panes[2], w[9]];
            let mut columns = [x; COLUMNS + 1];
            for (i, width) in widths.iter().enumerate() {
                columns[i + 1] = columns[i] + width;
            }

            for child in obj.children().iter().filter(|c| c.get_visible()) {
                let cell = |name: &str| obj.child_property::<i32>(child, name).max(0) as usize;
                let (left, top) = (cell("left-attach").min(COLUMNS), cell("top-attach").min(ROWS));
                let right = (left + cell("width")).min(COLUMNS);
                let bottom = (top + cell("height")).min(ROWS);
                let child_width = columns[right] - columns[left];
                let mut child_x = columns[left];
                if obj.direction() == gtk::TextDirection::Rtl {
                    child_x = x + width - (child_x - x) - child_width;
                }
                let child_height = y_rows[bottom] - y_rows[top];
                child.size_allocate(&Allocation::new(
                    child_x,
                    y_rows[top],
                    child_width,
                    child_height,
                ));
            }

            if obj.is_realized() {
                for (i, position) in [pos1, pos2].into_iter().enumerate() {
                    self.handles[i].set_visible(obj.is_mapped() && separators[i] > 0);
                    self.handles[i].move_resize(position, y_rows[0], separators[i], rows[0]);
                }
            }
        }

        fn draw(&self, context: &Context) -> Propagation {
            self.parent_draw(context);
            for handle in &self.handles {
                handle.draw(self.obj().upcast_ref(), context);
            }
            Propagation::Proceed
        }
    }

    impl DiffGrid {
        fn handle_at(&self, window: Option<gdk::Window>) -> Option<usize> {
            let window = window?;
            self.handles.iter().position(|h| h.window.borrow().as_ref() == Some(&window))
        }

        /// The widths of the columns and heights of the rows that the children need.
        fn minimum_sizes(&self) -> ([i32; COLUMNS], [i32; ROWS]) {
            let (mut widths, mut heights) = ([0; COLUMNS], [0; ROWS]);
            for (row, height) in heights.iter_mut().enumerate() {
                for (column, width) in widths.iter_mut().enumerate() {
                    let child = self.obj().child_at(column as i32, row as i32);
                    let Some(child) = child.filter(|c| c.get_visible()) else { continue };
                    let (minimum, natural) = child.preferred_size();
                    // A child in several columns does not count for their widths.
                    if self.obj().child_property::<i32>(&child, "width") == 1 {
                        *width = minimum.width.max(*width);
                    }
                    // A minimum width may need more than the minimum height.
                    *height = minimum.height.max(natural.height).max(*height);
                }
            }
            (widths, heights)
        }

        /// Where the areas between the panes start.
        fn positions(
            &self,
            x_min: i32,
            x_max: i32,
            separators: [i32; 2],
            panes: [i32; 3],
        ) -> [i32; 2] {
            let [sep1, sep2] = separators.map(f64::from);
            let (x_min, x_max) = (f64::from(x_min), f64::from(x_max));
            let remaining = (x_max - x_min - sep1 - sep2).max(0.0);
            let mut pos1 = self.handles[0].position(remaining, x_min);
            let mut pos2 = self.handles[1].position(remaining, x_min + sep1);

            let mut panes = panes.map(f64::from);
            if self.drag_handle.get().is_none() {
                let count = panes.iter().filter(|&&p| p > 0.0).count().max(1);
                for pane in panes.iter_mut().filter(|p| **p > 0.0) {
                    *pane = remaining / count as f64;
                }
            }
            let min1 = x_min + panes[0];
            let max2 = x_max - panes[2] - sep2;
            let between = sep1 + panes[1];
            if panes[0] == 0.0 {
                pos1 = min1;
            }
            if panes[2] == 0.0 {
                pos2 = max2;
            }
            if panes[1] == 0.0 {
                if panes[2] == 0.0 {
                    pos1 = pos2 - sep2;
                } else {
                    pos2 = pos1 + sep1;
                }
            }
            // The handle that was moved last pushes the other one.
            if self.drag_handle.get() == Some(1) {
                pos2 = pos2.max(min1 + between).min(max2);
                pos1 = pos1.max(min1).min(pos2 - between);
            } else {
                pos1 = pos1.max(min1).min(max2 - between);
                pos2 = pos2.max(pos1 + between).min(max2);
            }
            self.handles[0].set_position(pos1);
            self.handles[1].set_position(pos2);
            [pos1, pos2].map(|p| p.round_ties_even() as i32)
        }
    }
}

glib::wrapper! {
    pub struct DiffGrid(ObjectSubclass<imp::DiffGrid>)
        @extends gtk::Grid, gtk::Container, gtk::Widget,
        @implements gtk::Buildable, gtk::Orientable;
}
