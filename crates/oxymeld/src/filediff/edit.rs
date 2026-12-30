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

//! Copying, deleting and merging changes, undo, and synchronization points.

use super::{FileDiff, MSG_SYNCPOINTS};
use crate::actiongutter::ChunkAction;
use crate::bufferlines::LineTexts;
use crate::misc::error_dialog;
use crate::sourceview::AnimationType;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::TextMark;
use oxymeld_core::i18n::tr;
use oxymeld_core::matchers::merge::{merge_2_files, merge_3_files};
use oxymeld_core::matchers::myers::DiffChunk;

/// The texts of several buffers, to read their lines.
pub(super) struct Texts(Vec<LineTexts>);

impl Texts {
    pub(super) fn new(doc: &FileDiff) -> Self {
        let read = |pane| {
            let buffer = doc.buffer(pane);
            LineTexts::read(&buffer, 0..buffer.line_count() as usize)
        };
        Texts(doc.panes().map(read).collect())
    }

    /// Call `f` with a function that returns a line of a pane.
    pub(super) fn with_lines<R>(&self, f: impl FnOnce(&dyn Fn(usize, i64) -> String) -> R) -> R {
        let lines: Vec<Vec<&str>> = self.0.iter().map(LineTexts::as_strs).collect();
        f(&|pane, line| lines[pane].get(line as usize).copied().unwrap_or_default().to_owned())
    }
}

impl FileDiff {
    // Single changes

    pub(super) fn run_chunk_action(
        &self,
        action: ChunkAction,
        from: usize,
        to: usize,
        chunk: &DiffChunk,
    ) {
        match action {
            ChunkAction::Replace => self.replace_chunk(from, to, chunk),
            ChunkAction::Delete => self.delete_chunk(from, chunk),
            ChunkAction::CopyUp => self.copy_chunk(from, to, chunk, true),
            ChunkAction::CopyDown => self.copy_chunk(from, to, chunk, false),
        }
    }

    /// The change at the cursor, between two panes.
    fn action_chunk(
        &self,
        from: Option<usize>,
        to: Option<usize>,
    ) -> Option<(usize, usize, DiffChunk)> {
        let is_valid = |pane: &usize| *pane < self.num_panes();
        let (from, to) = (from.filter(is_valid)?, to.filter(is_valid)?);
        let index = self.imp().cursor.get().chunk?;
        let chunk = self.imp().differ.borrow().get_chunk(index, from, Some(to))?;
        Some((from, to, chunk))
    }

    /// The pane with the focus and the one beside it.
    fn action_panes(&self, direction: isize) -> (Option<usize>, Option<usize>) {
        let pane = self.focused_pane();
        (pane, pane.and_then(|p| p.checked_add_signed(direction)))
    }

    pub(super) fn push_change(&self, direction: isize) {
        let (from, to) = match (self.num_panes(), direction) {
            (2, -1) => (Some(1), Some(0)),
            (2, _) => (Some(0), Some(1)),
            _ => self.action_panes(direction),
        };
        if let Some((from, to, chunk)) = self.action_chunk(from, to) {
            self.replace_chunk(from, to, &chunk);
        }
    }

    pub(super) fn pull_change(&self, direction: isize) {
        let (to, from) = self.action_panes(direction);
        if let Some((from, to, chunk)) = self.action_chunk(from, to) {
            self.replace_chunk(from, to, &chunk);
        }
    }

    pub(super) fn copy_change(&self, direction: isize, copy_up: bool) {
        let (from, to) = self.action_panes(direction);
        if let Some((from, to, chunk)) = self.action_chunk(from, to) {
            self.copy_chunk(from, to, &chunk, copy_up);
        }
    }

    pub(super) fn delete_change(&self) {
        let (Some(pane), Some(index)) = (self.focused_pane(), self.imp().cursor.get().chunk) else {
            return;
        };
        let chunk = self.imp().differ.borrow().get_chunk(index, pane, None);
        if let Some(chunk) = chunk {
            self.delete_chunk(pane, &chunk);
        }
    }

    fn highlight(&self, pane: usize, marks: (Option<TextMark>, Option<TextMark>), colour: &str) {
        if let (Some(start), Some(end)) = marks {
            let kind = AnimationType::Fill;
            self.view(pane).add_fading_highlight((start, end), colour, 500_000, kind, 1.0);
        }
    }

    fn lines_of_chunk(&self, pane: usize, chunk: &DiffChunk) -> String {
        let buffer = self.buffer(pane);
        let start = buffer.iter_at_line_or_eof(chunk.start_a as i32);
        let end = buffer.iter_at_line_or_eof(chunk.end_a as i32);
        buffer.text(&start, &end, false).map(String::from).unwrap_or_default()
    }

    /// Insert the lines of a change above or below those in the other pane.
    fn copy_chunk(&self, from: usize, to: usize, chunk: &DiffChunk, copy_up: bool) {
        let buffer = self.buffer(to);
        let mut text = self.lines_of_chunk(from, chunk);
        let line = if copy_up { chunk.start_b } else { chunk.end_b } as i32;
        if copy_up
            && chunk.end_a as i32 >= self.buffer(from).line_count()
            && (chunk.start_b as i32) < buffer.line_count()
        {
            // The last line has no line end.
            text.push('\n');
        }
        let start = buffer.create_mark(None, &buffer.iter_at_line_or_eof(line), true);
        let end = buffer.insert_at_line(line, &text);
        self.highlight(to, (start, buffer.create_mark(None, &end, true)), "insert");
    }

    /// Replace the lines in the other pane.
    fn replace_chunk(&self, from: usize, to: usize, chunk: &DiffChunk) {
        let buffer = self.buffer(to);
        let text = self.lines_of_chunk(from, chunk);
        let line = chunk.start_b as i32;
        let mut start = buffer.iter_at_line_or_eof(line);
        let mut end = buffer.iter_at_line_or_eof(chunk.end_b as i32);
        let start_mark = buffer.create_mark(None, &start, true);
        buffer.begin_user_action();
        buffer.delete(&mut start, &mut end);
        let new_end = buffer.insert_at_line(line, &text);
        // Placing the cursor can change the buffer's text, but never does.
        let end_mark = buffer.create_mark(None, &new_end, true);
        buffer.place_cursor(&buffer.iter_at_line(line));
        buffer.end_user_action();
        let colour = if chunk.start_a == chunk.end_a { "conflict" } else { "insert" };
        self.highlight(to, (start_mark, end_mark), colour);
    }

    fn delete_chunk(&self, pane: usize, chunk: &DiffChunk) {
        let buffer = self.buffer(pane);
        let mut start = buffer.iter_at_line_or_eof(chunk.start_a as i32);
        if chunk.end_a as i32 >= buffer.line_count() {
            // Remove the previous line end, because the last line has none.
            start.backward_cursor_position();
        }
        let mut end = buffer.iter_at_line_or_eof(chunk.end_a as i32);
        buffer.delete(&mut start, &mut end);
        let marks =
            (buffer.create_mark(None, &start, true), buffer.create_mark(None, &start, true));
        self.highlight(pane, marks, "conflict");
    }

    // All changes

    fn replace_text(&self, pane: usize, text: &str, scroll_like: usize) {
        self.with_later_vscroll(scroll_like, || {
            let buffer = self.buffer(pane);
            buffer.begin_user_action();
            buffer.set_text(text);
            buffer.end_user_action();
        });
    }

    /// Copy all changes that are not conflicts from the pane beside this one.
    pub(super) fn pull_all_changes(&self, direction: isize) {
        let (Some(to), Some(from)) = self.action_panes(direction) else { return };
        if from >= self.num_panes() {
            return;
        }
        let count = self.buffer(to).line_count().into();
        let text = Texts::new(self)
            .with_lines(|line| merge_2_files(&self.imp().differ.borrow(), line, from, to, count));
        self.replace_text(to, &text, from);
    }

    /// Copy all changes that are not conflicts from both sides to the middle pane.
    pub(super) fn merge_all_changes(&self) {
        if self.num_panes() != 3 {
            return;
        }
        let count = self.buffer(1).line_count().into();
        let (text, _) = Texts::new(self)
            .with_lines(|line| merge_3_files(&self.imp().differ.borrow(), line, count, false));
        self.replace_text(1, &text, 0);
    }

    pub(super) fn undo_or_redo(&self, undo: bool) {
        let sequence = self.undo_sequence();
        let panes = match undo {
            true if sequence.can_undo() => sequence.undo(),
            false if sequence.can_redo() => sequence.redo(),
            _ => return,
        };
        for pane in panes {
            if let Some(cursor) = self.buffer(pane).get_insert() {
                self.view(pane).scroll_mark_onscreen(&cursor);
            }
        }
    }

    // Synchronization points

    pub(super) fn add_sync_point(&self) {
        let Some(pane) = self.focused_pane() else { return };
        let buffer = self.buffer(pane);
        let place = buffer.iter_at_offset(buffer.cursor_position());
        if let Some(mark) = buffer.create_mark(None, &place, false) {
            self.syncpoints().borrow_mut().add(pane, mark);
            self.refresh_sync_points();
        }
    }

    pub(super) fn remove_sync_point(&self) {
        let Some(pane) = self.focused_pane() else { return };
        if let Some(cursor) = self.buffer(pane).get_insert() {
            let removed = self.syncpoints().borrow_mut().remove(pane, &cursor);
            if removed {
                self.refresh_sync_points();
            }
        }
    }

    fn refresh_sync_points(&self) {
        for pane in self.panes() {
            let points = self.syncpoints().borrow().points(pane).to_vec();
            self.view(pane).set_syncpoints(points.into_iter().map(Some).collect());
        }
        let has_points = !self.syncpoints().borrow().valid_points().is_empty();
        if has_points {
            for area in &self.widgets().msgarea_mgr {
                let message = area.new_from_text_and_icon(
                    &tr("Live comparison updating disabled"),
                    Some(&tr("Live updating of comparisons is disabled when \
                        synchronization points are active. You can still \
                        manually refresh the comparison, and live updates will \
                        resume when synchronization points are cleared.")),
                    None,
                );
                area.set_msg_id(MSG_SYNCPOINTS);
                message.show_all();
            }
        }
        self.refresh_comparison();
    }

    pub(super) fn clear_sync_points(&self) {
        self.syncpoints().borrow_mut().clear();
        for view in &self.widgets().textview {
            view.set_syncpoints(Vec::new());
        }
        for area in &self.widgets().msgarea_mgr {
            if area.msg_id() == Some(MSG_SYNCPOINTS) {
                area.clear();
            }
        }
        self.refresh_comparison();
    }

    /// The lines of the synchronization points for the comparison with the middle pane.
    pub(super) fn syncpoint_lines(&self) -> [Vec<(usize, usize)>; 2] {
        let line =
            |pane: usize, mark: &TextMark| self.buffer(pane).iter_at_mark(mark).line() as usize;
        let points = self.syncpoints().borrow().valid_points();
        let pairs = |other: usize| {
            let points = points.iter().filter(|p| p.len() > other.max(1));
            points.map(|p| (line(1, &p[1]), line(other, &p[other]))).collect()
        };
        [pairs(0), pairs(2)]
    }

    pub(super) fn swap_panes(&self) {
        let files: Vec<_> = self.panes().map(|p| self.buffer(p).data().gfile()).collect();
        let is_modified = self.panes().any(|p| self.buffer(p).is_modified());
        if is_modified || files.iter().any(Option::is_none) {
            error_dialog(
                &tr("Can't swap unsaved files"),
                &tr("Files must be saved to disk before swapping panes."),
            );
            return;
        }
        if self.imp().meta.borrow().tablabel.as_ref().is_some_and(|l| !l.is_empty()) {
            error_dialog(
                &tr("Can't swap version control comparisons"),
                &tr("Swapping panes is not supported in version control mode."),
            );
            return;
        }
        let [left, right, _] = self
            .widgets()
            .filelabel
            .each_ref()
            .map(|l| ButtonExt::label(l).map(String::from).unwrap_or_default());
        self.set_pane_labels(&[right, left]);
        self.set_files(&[files[1].clone(), files[0].clone()], &[]);
    }
}
