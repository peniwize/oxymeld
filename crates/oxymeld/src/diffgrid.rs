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
//!
//! The columns are: the first pane, three for what is between it and the second one, the second pane,
//! again three, the third pane, and the overview.  Row 1 gets the height that is left.

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{glib, Orientation};
use std::cell::{Cell, OnceCell, RefCell};

const COLUMNS: usize = 10;
const ROWS: usize = 4;

/// Where a separator is between the panes
#[derive(Default)]
struct Separator {
    /// Between 0 and 1
    position: Cell<f64>,
    /// The width of all panes, and the offset of this separator
    transform: Cell<(f64, f64)>,
    /// Start and width of its area when it was drawn last
    area: Cell<(i32, i32)>,
}

impl Separator {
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
}

/// A child and the cells that it covers: column, row, columns, rows
struct Child {
    widget: gtk::Widget,
    area: [usize; 4],
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct DiffGrid {
        children: RefCell<Vec<Child>>,
        separators: [Separator; 2],
        handles: OnceCell<[gtk::Widget; 2]>,
        /// The separator that is being moved, and where it was
        drag: Cell<Option<(usize, f64)>>,
        /// The separator that was moved last
        moved: Cell<Option<usize>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for DiffGrid {
        const NAME: &'static str = "DiffGrid";
        type Type = super::DiffGrid;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("diff-grid");
        }
    }

    impl ObjectImpl for DiffGrid {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.set_overflow(gtk::Overflow::Hidden);
            let handles = [0, 1].map(|_| {
                let handle = gtk::Box::builder().css_classes(["pane-handle"]).build();
                let line = gtk::Separator::new(Orientation::Vertical);
                line.set_hexpand(true);
                line.set_halign(gtk::Align::Center);
                handle.append(&line);
                handle.set_cursor_from_name(Some("col-resize"));
                handle.set_parent(&*obj);
                handle.upcast::<gtk::Widget>()
            });
            let _ = self.handles.set(handles);

            let drag = gtk::GestureDrag::new();
            let weak = obj.downgrade();
            drag.connect_drag_begin(move |gesture, x, y| {
                let index = weak.upgrade().and_then(|obj| obj.imp().start_drag(x, y));
                let state = match index {
                    Some(_) => gtk::EventSequenceState::Claimed,
                    None => gtk::EventSequenceState::Denied,
                };
                gesture.set_state(state);
            });
            let weak = obj.downgrade();
            drag.connect_drag_update(move |_, x, _| {
                let Some(obj) = weak.upgrade() else { return };
                let imp = obj.imp();
                let Some((index, start)) = imp.drag.get() else { return };
                imp.separators[index].set_position((start + x).round_ties_even());
                imp.moved.set(Some(index));
                obj.queue_allocate();
            });
            obj.add_controller(drag);
        }

        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
            self.children.take();
        }
    }

    impl WidgetImpl for DiffGrid {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::ConstantSize
        }

        fn measure(&self, orientation: Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            let (widths, heights) = self.minimum_sizes();
            if orientation == Orientation::Vertical {
                let height = heights.iter().sum();
                return (height, height, -1, -1);
            }
            let mut natural = widths;
            for child in self.children.borrow().iter().filter(|c| c.widget.should_layout()) {
                let [column, _, columns, _] = child.area;
                if columns == 1 {
                    let width = child.widget.measure(orientation, -1).1;
                    natural[column] = width.max(natural[column]);
                }
            }
            (widths.iter().sum(), natural.iter().sum(), -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            let (w, rows) = self.minimum_sizes();
            let y_rows = [0, rows[0], height - rows[2] - rows[3], height - rows[3], height];
            let x_max = width - w[9];
            let gaps = [w[1] + w[2] + w[3], w[5] + w[6] + w[7]];
            let [pos1, pos2] = self.positions(x_max, gaps, [w[0], w[4], w[8]]);
            let panes = [pos1, pos2 - pos1 - gaps[0], x_max - pos2 - gaps[1]];
            let widths = [panes[0], w[1], w[2], w[3], panes[1], w[5], w[6], w[7], panes[2], w[9]];
            let mut columns = [0; COLUMNS + 1];
            for (i, width) in widths.iter().enumerate() {
                columns[i + 1] = columns[i] + width;
            }

            let is_rtl = self.obj().direction() == gtk::TextDirection::Rtl;
            let place = |child: &gtk::Widget, x: i32, y: i32, child_width: i32, height: i32| {
                let x = if is_rtl { width - x - child_width } else { x };
                let place = gtk::Allocation::new(x, y, child_width.max(0), height.max(0));
                child.size_allocate(&place, -1);
            };
            for child in self.children.borrow().iter().filter(|c| c.widget.should_layout()) {
                let [left, top, columns_used, rows_used] = child.area;
                let (x, y) = (columns[left], y_rows[top]);
                let (right, bottom) = (columns[left + columns_used], y_rows[top + rows_used]);
                place(&child.widget, x, y, right - x, bottom - y);
            }
            let handles = self.handles.get().expect("set by the constructor");
            for (i, position) in [pos1, pos2].into_iter().enumerate() {
                handles[i].set_child_visible(gaps[i] > 0);
                self.separators[i].area.set((position, gaps[i]));
                if gaps[i] > 0 {
                    // Not measured by the grid, because their size does not matter.
                    handles[i].measure(Orientation::Horizontal, -1);
                    place(&handles[i], position, 0, gaps[i], rows[0]);
                }
            }
        }
    }

    impl DiffGrid {
        pub fn attach(&self, widget: gtk::Widget, area: [usize; 4]) {
            let [column, row, columns, rows] = area;
            assert!(column + columns <= COLUMNS && row + rows <= ROWS, "outside of the grid");
            widget.set_parent(&*self.obj());
            self.children.borrow_mut().push(Child { widget, area });
        }

        /// Begin to move the separator at a place, if there is one.
        fn start_drag(&self, x: f64, y: f64) -> Option<usize> {
            let handles = self.handles.get()?;
            let index = handles.iter().position(|handle| {
                let area =
                    handle.compute_bounds(&*self.obj()).filter(|_| handle.is_child_visible());
                let point = gtk::graphene::Point::new(x as f32, y as f32);
                area.is_some_and(|a| a.contains_point(&point))
            });
            let start = index.map(|i| (i, f64::from(self.separators[i].area.get().0)));
            self.drag.set(start);
            index
        }

        /// The widths of the columns and heights of the rows that the children need.
        fn minimum_sizes(&self) -> ([i32; COLUMNS], [i32; ROWS]) {
            let (mut widths, mut heights) = ([0; COLUMNS], [0; ROWS]);
            for child in self.children.borrow().iter().filter(|c| c.widget.should_layout()) {
                let [column, row, columns, rows] = child.area;
                // A child in several columns does not count for their widths.
                if columns == 1 {
                    let minimum = child.widget.measure(Orientation::Horizontal, -1).0;
                    widths[column] = minimum.max(widths[column]);
                }
                if rows == 1 {
                    let (minimum, natural, ..) = child.widget.measure(Orientation::Vertical, -1);
                    // Texts have a natural height that is that of all their lines.
                    let height = if row == 1 { minimum } else { natural };
                    heights[row] = height.max(heights[row]);
                }
            }
            (widths, heights)
        }

        /// Where the areas between the panes start.
        fn positions(&self, x_max: i32, gaps: [i32; 2], panes: [i32; 3]) -> [i32; 2] {
            let [gap1, gap2] = gaps.map(f64::from);
            let x_max = f64::from(x_max);
            let remaining = (x_max - gap1 - gap2).max(0.0);
            let mut pos1 = self.separators[0].position(remaining, 0.0);
            let mut pos2 = self.separators[1].position(remaining, gap1);

            let mut panes = panes.map(f64::from);
            if self.moved.get().is_none() {
                let count = panes.iter().filter(|&&p| p > 0.0).count().max(1);
                for pane in panes.iter_mut().filter(|p| **p > 0.0) {
                    *pane = remaining / count as f64;
                }
            }
            let min1 = panes[0];
            let max2 = x_max - panes[2] - gap2;
            let between = gap1 + panes[1];
            if panes[0] == 0.0 {
                pos1 = min1;
            }
            if panes[2] == 0.0 {
                pos2 = max2;
            }
            if panes[1] == 0.0 {
                if panes[2] == 0.0 {
                    pos1 = pos2 - gap2;
                } else {
                    pos2 = pos1 + gap1;
                }
            }
            // The separator that was moved last pushes the other one.
            if self.moved.get() == Some(1) {
                pos2 = pos2.max(min1 + between).min(max2);
                pos1 = pos1.max(min1).min(pos2 - between);
            } else {
                pos1 = pos1.max(min1).min(max2 - between);
                pos2 = pos2.max(pos1 + between).min(max2);
            }
            self.separators[0].set_position(pos1);
            self.separators[1].set_position(pos2);
            [pos1, pos2].map(|p| p.round_ties_even() as i32)
        }
    }
}

glib::wrapper! {
    pub struct DiffGrid(ObjectSubclass<imp::DiffGrid>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for DiffGrid {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl DiffGrid {
    /// Add a widget that covers some cells of the grid.
    pub fn attach(
        &self,
        widget: &impl IsA<gtk::Widget>,
        (column, row): (usize, usize),
        (columns, rows): (usize, usize),
    ) {
        self.imp().attach(widget.clone().upcast(), [column, row, columns, rows]);
    }
}
