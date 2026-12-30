// SPDX-FileCopyrightText: 2002-2006 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2009-2019 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/filediff.py` of Meld 3.24.1.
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

//! Navigation, scrolling and layout of the file comparison.

use super::{CursorDetails, FileDiff};
use crate::linkmap::PairChanges;
use crate::sourceview::AnimationType;
use crate::ui::gtkutil::is_text_measured;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, Adjustment};
use oxymeld_core::matchers::myers::DiffChunk;
use oxymeld_core::misc::calc_syncpoint;
use std::cell::Cell;
use std::rc::Rc;

/// Holds a lock until it goes out of scope.
///
/// Scrolling one pane scrolls the others, which must not scroll the first one again.
struct ScrollLock<'a>(&'a Cell<bool>);

impl<'a> ScrollLock<'a> {
    fn new(lock: &'a Cell<bool>) -> Option<Self> {
        (!lock.replace(true)).then(|| ScrollLock(lock))
    }
}

impl Drop for ScrollLock<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

impl FileDiff {
    pub(super) fn update_overview_map_style(&self) {
        let style = self.overview_map_style();
        let widgets = self.widgets();
        widgets.chunkmap_hbox.set_visible(style == "chunkmap");
        let is_sourcemap = matches!(&style[..], "compact-sourcemap" | "full-sourcemap");
        widgets.sourcemap_hbox.set_visible(is_sourcemap);
        for map in &widgets.sourcemap {
            map.set_compact_view(style == "compact-sourcemap");
        }
    }

    pub(super) fn set_num_panes(&self, n: usize) {
        self.imp().base.num_panes.set(n);
        let w = self.widgets();
        fn show<T: IsA<gtk::Widget>>(widgets: &[T], count: usize) {
            for (i, widget) in widgets.iter().enumerate() {
                widget.set_visible(i < count);
            }
        }
        show(&w.vbox, n);
        show(&w.file_toolbar, n);
        show(&w.sourcemap, n);
        show(&w.statusbar, n);
        show(&w.chunkmap, n);
        show(&w.linkmap, n - 1);
        show(&w.dummy_toolbar_linkmap, n - 1);
        show(&w.actiongutter, (n - 1) * 2);
        show(&w.dummy_toolbar_actiongutter, (n - 1) * 2);
        self.set_action_enabled("format-as-patch", n > 1);

        for pane in 0..n {
            let weak = self.downgrade();
            let chunks = move |start: i32, end: i32| {
                let Some(obj) = weak.upgrade() else { return Vec::new() };
                let differ = obj.imp().differ.borrow();
                differ.single_changes_in(pane, (start.into(), end.into())).collect()
            };
            let weak = self.downgrade();
            let is_current = move |chunk: &DiffChunk| {
                weak.upgrade().is_some_and(|obj| obj.is_current_chunk(pane, chunk))
            };
            self.view(pane).set_chunks(Rc::new(chunks), Rc::new(is_current));
        }
        if n > 1 {
            for (map, left) in w.linkmap.iter().zip([0, n - 2]) {
                let weak = self.downgrade();
                let changes: PairChanges = Rc::new(move |panes, lines| {
                    let Some(obj) = weak.upgrade() else { return Vec::new() };
                    let differ = obj.imp().differ.borrow();
                    differ
                        .pair_changes_in(panes[0], panes[1], lines[0], lines[1])
                        .map(|chunk| (chunk, obj.is_current_chunk(panes[0], &chunk)))
                        .collect()
                });
                map.associate((self.view(left), left), (self.view(left + 1), left + 1), changes);
            }
        }
        for (pane, button) in w.file_save_button.iter().enumerate().take(n) {
            button.set_sensitive(self.buffer(pane).is_modified());
        }
        self.redraw();
        self.recompute_label();
    }

    /// Whether the cursor is in the same change as the first line of this one.
    fn is_current_chunk(&self, pane: usize, chunk: &DiffChunk) -> bool {
        let index = self.imp().differ.borrow().locate_chunk(pane, chunk.start_a).0;
        index == self.imp().cursor.get().chunk
    }

    pub(super) fn redraw(&self) {
        for view in &self.widgets().textview {
            view.queue_draw();
        }
        for map in &self.widgets().sourcemap {
            map.queue_draw();
        }
        self.redraw_between_panes();
    }

    /// Redraw what is drawn at the heights of the lines on both sides.
    pub(super) fn redraw_between_panes(&self) {
        for map in &self.widgets().linkmap {
            map.queue_draw();
        }
        for gutter in &self.widgets().actiongutter {
            gutter.queue_draw();
        }
    }

    // Moving to changes

    /// Scroll all panes to a change.
    fn scroll_to_chunk(&self, index: usize, tolerance: f64) {
        let starts = self.imp().differ.borrow().get_chunk_starts(index);
        for (pane, start) in starts.into_iter().enumerate() {
            let Some(start) = start else { continue };
            if !is_text_measured(self.view(pane)) {
                self.view(pane).jump_to_line(start as i32, 0.5);
                continue;
            }
            let mut place = self.buffer(pane).iter_at_line(start as i32);
            self.view(pane).scroll_to_iter(&mut place, tolerance, true, 0.5, 0.5);
        }
    }

    /// Move the cursor to a change.  `pane` is by default the one with the focus.
    pub(super) fn go_to_chunk(&self, target: Option<usize>, pane: Option<usize>, centered: bool) {
        let pane = pane.or_else(|| self.focused_pane()).unwrap_or(if self.num_panes() > 1 {
            1
        } else {
            0
        });
        let chunk = target.and_then(|t| self.imp().differ.borrow().get_chunk(t, pane, None));
        let (Some(target), Some(chunk)) = (target, chunk) else {
            self.error_bell();
            return;
        };

        let (buffer, view) = (self.buffer(pane), self.view(pane));
        let (start, end) = (chunk.start_a as i32, chunk.end_a as i32);
        if self.imp().cursor.get().line != Some(start) {
            buffer.place_cursor(&buffer.iter_at_line(start));
        }
        // Show the change in all panes, but the cursor in any case.
        let tolerance = if centered { 0.0 } else { 0.2 };
        self.scroll_to_chunk(target, tolerance);
        if !is_text_measured(view) {
            view.jump_to_line(start, 0.5);
        } else if let Some(cursor) = buffer.get_insert() {
            view.scroll_to_mark(&cursor, tolerance, true, 0.5, 0.5);
        }
        // Help the eye to find the change.
        let marks = [start, end]
            .map(|line| buffer.create_mark(None, &buffer.iter_at_line_or_eof(line), true));
        if let [Some(start), Some(end)] = marks {
            let kind = AnimationType::Stroke;
            view.add_fading_highlight((start, end), "focus-highlight", 400_000, kind, 0.3);
        }
    }

    /// Go to the next or the previous change.
    ///
    /// With `use_viewport` this is relative to the text on the screen instead of to the cursor.
    pub(super) fn next_diff(&self, direction: gdk::ScrollDirection, use_viewport: bool) {
        let is_down = direction == gdk::ScrollDirection::Down;
        let CursorDetails { pane, prev, next, .. } = self.imp().cursor.get();
        let mut target = if is_down { next } else { prev };
        if use_viewport {
            let Some(pane) = pane else { return };
            let view = self.view(pane);
            let area = view.visible_rect();
            let is_visible = |index| {
                let chunk = self.imp().differ.borrow().get_chunk(index, pane, None);
                chunk.is_some_and(|chunk| {
                    let start = self.buffer(pane).iter_at_line(chunk.start_a as i32);
                    let y = view.line_yrange(&start).0;
                    area.y() <= y && y <= area.y() + area.height()
                })
            };
            // A change on the screen is the next one even if the middle of the screen is
            // beyond it.  Otherwise it could not be passed at the end of a document.
            if !target.is_some_and(is_visible) {
                let middle = area.y() + area.height() / 2;
                let line = view.line_at_y(middle).0.line();
                let (_, prev, next) = self.imp().differ.borrow().locate_chunk(1, line.into());
                target = if is_down { next } else { prev };
            }
        }
        self.go_to_chunk(target, None, false);
    }

    // Moving between panes

    pub(super) fn move_cursor(&self, pane: usize, line: i32, focus: bool) {
        let (buffer, view) = (self.buffer(pane), self.view(pane));
        if focus {
            view.grab_focus();
        }
        buffer.place_cursor(&buffer.iter_at_line(line));
        if let Some(cursor) = buffer.get_insert() {
            view.scroll_to_mark(&cursor, 0.1, true, 0.5, 0.5);
        }
    }

    pub(super) fn move_to_pane(&self, offset: i32) {
        let count = self.num_panes() as i32;
        let cursor = self.imp().cursor.get();
        // Without a pane that has the focus, "next" is the first one, as in the original.
        let focused = self.focused_pane();
        let from = focused.map_or(-1, |p| p as i32);
        let new_pane = (from + offset).rem_euclid(count) as usize;
        let Some(pane) = focused.or(cursor.pane) else { return };
        let line = i64::from(cursor.line.unwrap_or(0));
        let new_line = self.corresponding_line(cursor.chunk, line, pane, new_pane);
        self.move_cursor(new_pane, new_line as i32, true);
    }

    /// The range of equal lines around a line, in both panes, as if it were a change.
    fn equal_lines(&self, pane0: usize, pane1: usize, line: i64) -> [i64; 4] {
        let last_line = |pane| i64::from(self.buffer(pane).line_count()) - 1;
        let differ = self.imp().differ.borrow();
        let (_, prev, next) = differ.locate_chunk(pane0, line);
        // A change can be absent between these two panes.
        let chunk = |i| differ.get_chunk(i, pane0, Some(pane1));
        let before = prev.and_then(|prev| (0..=prev).rev().find_map(chunk));
        let after = next.and_then(|next| (next..differ.diff_count()).find_map(chunk));
        let (start0, start1) = before.map_or((0, 0), |c| (c.end_a, c.end_b));
        let (end0, end1) =
            after.map_or_else(|| (last_line(pane0), last_line(pane1)), |c| (c.start_a, c.start_b));
        [start0, end0, start1, end1]
    }

    /// The line in another pane that is about the same as this one.
    fn corresponding_line(
        &self,
        chunk: Option<usize>,
        line: i64,
        pane: usize,
        new_pane: usize,
    ) -> i64 {
        if pane.abs_diff(new_pane) == 2 {
            let middle = self.corresponding_line(chunk, line, pane, 1);
            return self.corresponding_line(chunk, middle, 1, new_pane);
        }
        let current =
            chunk.and_then(|c| self.imp().differ.borrow().get_chunk(c, pane, Some(new_pane)));
        let [start, end, new_start, new_end] = match current {
            Some(c) => [c.start_a, c.end_a, c.start_b, c.end_b],
            None => self.equal_lines(pane, new_pane, line),
        };

        // Leave the cursor alone if it is at the right place already.
        let buffer = self.buffer(new_pane);
        let cursor_line = i64::from(buffer.iter_at_offset(buffer.cursor_position()).line());
        let cursor_chunk = self.imp().differ.borrow().locate_chunk(new_pane, cursor_line).0;
        let is_there = match cursor_chunk {
            Some(_) => cursor_chunk == chunk,
            None => self.equal_lines(pane, new_pane, cursor_line)[2..] == [new_start, new_end],
        };
        if is_there {
            return cursor_line;
        }
        let part = if end == start { 0.0 } else { (line - start) as f64 / (end - start) as f64 };
        new_start + (part * (new_end - new_start) as f64) as i64
    }

    // Scrolling

    pub(super) fn sync_hscroll(&self, adjustment: &Adjustment) {
        if self.lock_scrolling() {
            return;
        }
        let Some(_lock) = ScrollLock::new(&self.imp().hscroll_locked) else { return };
        for pane in self.panes() {
            let other = self.widgets().scrolledwindow[pane].hadjustment();
            if other != *adjustment {
                other.set_value(adjustment.value());
            }
        }
    }

    /// Do something without scrolling the other panes, and scroll them later to match `pane`.
    pub(super) fn with_later_vscroll(&self, pane: usize, f: impl FnOnce()) {
        self.imp().vscroll_locked.set(true);
        f();
        let weak = self.downgrade();
        self.imp().base.scheduler.add_once(move || {
            if let Some(obj) = weak.upgrade() {
                obj.imp().vscroll_locked.set(false);
                obj.sync_vscroll(pane);
            }
        });
    }

    /// Whether lines that will be on the screen, if this one is at `y_align`, have no height yet.
    fn is_unmeasured_at(&self, pane: usize, line: i32, y_align: f64) -> bool {
        let (view, buffer) = (self.view(pane), self.buffer(pane));
        if is_text_measured(view) {
            return false;
        }
        let height = |line: i32| view.line_yrange(&buffer.iter_at_line(line)).1;
        let known_height = height(line);
        if known_height == 0 {
            return true;
        }
        let page = self.widgets().scrolledwindow[pane].vadjustment().page_size();
        let lines = |part: f64| ((part * page) as i32 / known_height - 1).max(0);
        let (above, below) = (lines(y_align), lines(1.0 - y_align));
        let last = buffer.line_count() - 1;
        height((line - above).max(0)) == 0 || height((line + below).min(last)) == 0
    }

    /// Have GTK measure the lines that will be on the screen if this one is at `y_align`.
    fn measure_at(&self, pane: usize, line: i32, y_align: f64) {
        if self.is_unmeasured_at(pane, line, y_align) {
            self.view(pane).jump_to_line(line, y_align);
        }
    }

    /// Scroll the other panes to the same text as in this one.
    pub(super) fn sync_vscroll(&self, mut master: usize) {
        if self.lock_scrolling() || master >= self.num_panes() {
            return;
        }
        if self.view(master).is_position_temporary() {
            return;
        }
        let Some(_lock) = ScrollLock::new(&self.imp().vscroll_locked) else { return };
        let scrolled = &self.widgets().scrolledwindow;
        let adjustment = scrolled[master].vadjustment();
        let syncpoint = calc_syncpoint(
            adjustment.value(),
            adjustment.lower(),
            adjustment.upper(),
            adjustment.page_size(),
        );

        // The position that is to be at the same height in all panes.  This is usually the middle
        // of the screen, except near the ends of the document.
        let sync_y = adjustment.value() + adjustment.page_size() * syncpoint;
        let place = self.view(master).line_at_y(sync_y as i32).0;
        let (line_y, height) = self.view(master).line_yrange(&place);
        // With a fraction, because scrolling is not smooth otherwise.
        let mut target =
            f64::from(place.line()) + (sync_y - f64::from(line_y)) / f64::from(height.max(1));

        // The outer panes follow the middle one, which follows the pane that was moved.
        let followers: &[usize] = match (master, self.num_panes()) {
            (_, 1) => &[],
            (0, 2) => &[1],
            (0, _) => &[1, 2],
            (1, 2) => &[0],
            (1, _) => &[0, 2],
            _ => &[1, 0],
        };
        for &pane in followers {
            // Find the change, or the equal lines, with the target line.
            let line_count = |pane| i64::from(self.buffer(pane).line_count());
            let (mut begin, mut end) = (0, line_count(master));
            let (mut other_begin, mut other_end) = (0, line_count(pane));
            for chunk in self.imp().differ.borrow().pair_changes(master, pane) {
                if chunk.start_a as f64 >= target {
                    (end, other_end) = (chunk.start_a, chunk.start_b);
                    break;
                } else if chunk.end_a as f64 >= target {
                    (begin, end) = (chunk.start_a, chunk.end_a);
                    (other_begin, other_end) = (chunk.start_b, chunk.end_b);
                    break;
                }
                (begin, other_begin) = (chunk.end_a, chunk.end_b);
            }
            let length = if end == begin { 1 } else { end - begin };
            let fraction = (target - begin as f64) / length as f64;
            let other_line = other_begin as f64 + fraction * (other_end - other_begin) as f64;

            let view = self.view(pane);
            let place = self.buffer(pane).iter_at_line(other_line as i32);
            self.measure_at(pane, place.line(), syncpoint);
            let (y, height) = view.line_yrange(&place);
            let line_part = if place.is_end() { 1.0 } else { other_line - other_line.trunc() };
            let mut value = f64::from(y) + line_part * f64::from(height);
            if syncpoint > 0.5 {
                // Near the end, take the margin below the text into account.
                value += f64::from(view.bottom_margin()) * (syncpoint - 0.5) / 0.5;
            }
            let adjustment = scrolled[pane].vadjustment();
            value -= adjustment.page_size() * syncpoint;
            let value =
                value.max(adjustment.lower()).min(adjustment.upper() - adjustment.page_size());
            adjustment.set_value(value.floor());
            if pane == 1 {
                (master, target) = (1, other_line);
            }
        }

        self.redraw_between_panes();
    }

    pub(super) fn upgrade_then(weak: &glib::WeakRef<Self>, f: impl FnOnce(&Self)) {
        if let Some(obj) = weak.upgrade() {
            f(&obj);
        }
    }
}
