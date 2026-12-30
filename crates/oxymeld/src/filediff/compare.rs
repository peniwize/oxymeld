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

//! Finding the differences between the texts, and showing them.

use super::edit::Texts;
use super::{FileComparisonMode, FileDiff, MSG_SAME, MSG_SLOW_HIGHLIGHT};
use crate::buffer::{BufferAction, MeldBuffer};
use crate::misc::error_dialog;
use crate::sourceview::language_from_file;
use crate::template::guard;
use glib::markup_escape_text;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{glib, ResponseType, TextIter, TextMark, TextTag};
use oxymeld_core::i18n::tr;
use oxymeld_core::line::LineKey;
use oxymeld_core::matchers::diffutil::MergedChunk;
use oxymeld_core::matchers::diffutil::{compute_diffs, merged_chunk_order, ChunkChanges, Differ};
use oxymeld_core::matchers::merge::merge_3_files;
use oxymeld_core::matchers::myers::{DiffChunk, Tag};
use oxymeld_core::misc::all_same;
use oxymeld_core::task::{pause, Step};
use pyre::Regex;
use sourceview4::prelude::*;
use sourceview4::NewlineType;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

/// Longer changes are highlighted as a whole, unless the user wants more.
const INLINE_LIMIT: i32 = 20_000;
/// Lines to read before other tasks get a chance to run
const LINES_PER_STEP: usize = 20_000;

/// Tells a thread to stop when it goes out of scope.
struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

type Diffs = [Vec<DiffChunk>; 2];

/// Compare texts in a thread, while other tasks can run.
async fn compute_in_thread(
    texts: Arc<Vec<Vec<LineKey>>>,
    syncpoints: [Vec<(usize, usize)>; 2],
) -> Option<Diffs> {
    let is_cancelled = Arc::new(AtomicBool::new(false));
    let cancel = CancelOnDrop(is_cancelled.clone());
    let (sender, receiver) = mpsc::channel();
    let compute = move || {
        let texts: Vec<&[LineKey]> = texts.iter().map(|t| &t[..]).collect();
        let keep_going = || !is_cancelled.load(Ordering::Relaxed);
        if let Ok(diffs) = compute_diffs(&texts, &syncpoints, &keep_going) {
            // Nobody waits for the result any more if this fails.
            let _ = sender.send(diffs);
        }
    };
    if let Err(error) = std::thread::Builder::new().name("diff".into()).spawn(compute) {
        glib::g_critical!("oxymeld", "Cannot start a thread: {error}");
        return None;
    }
    let result = loop {
        match receiver.recv_timeout(Duration::from_millis(10)) {
            Ok(diffs) => break Some(diffs),
            Err(mpsc::RecvTimeoutError::Timeout) => pause(Step::More).await,
            Err(mpsc::RecvTimeoutError::Disconnected) => break None,
        }
    };
    drop(cancel);
    result
}

fn chunk_iters(buffer: &MeldBuffer, start: i64, end: i64) -> (TextIter, TextIter) {
    (buffer.iter_at_line_or_eof(start as i32), buffer.iter_at_line_or_eof(end as i32))
}

fn newline_label(newline: NewlineType) -> String {
    match newline {
        NewlineType::CrLf => tr("DOS/Windows (CR-LF)"),
        NewlineType::Cr => tr("Mac OS (CR)"),
        _ => tr("UNIX (LF)"),
    }
}

/// One side of a change whose differing characters are being searched.
struct InlinePart {
    pane: usize,
    start: TextMark,
    end: TextMark,
    text: LineKey,
}

impl FileDiff {
    // Edits

    pub(super) fn disconnect_buffer_handlers(&self) {
        for view in &self.widgets().textview {
            view.set_sensitive(false);
        }
        for (buffer, handler) in self.imp().buffer_handlers.take() {
            buffer.disconnect(handler);
        }
    }

    pub(super) fn connect_buffer_handlers(&self) {
        for view in &self.widgets().textview {
            view.set_sensitive(true);
        }
        if self.imp().buffer_handlers.borrow().is_empty() {
            for pane in 0..3 {
                self.connect_buffer(pane);
            }
        }
        if self.imp().mode.get() == FileComparisonMode::AutoMerge {
            self.view(0).set_editable(false);
            self.view(2).set_editable(false);
        }
    }

    fn connect_buffer(&self, pane: usize) {
        let buffer = self.buffer(pane);
        let weak = self.downgrade();
        let insert = buffer.connect_insert_text(move |buffer, place, text| {
            Self::upgrade_then(&weak, |obj| {
                let Some(buffer) = buffer.downcast_ref() else { return };
                let action = BufferAction::insertion(buffer, pane, place.offset(), text);
                obj.undo_sequence().add_action(action);
                obj.imp().insertion_line.set(place.line());
            });
        });
        let weak = self.downgrade();
        let delete = buffer.connect_delete_range(move |buffer, start, end| {
            Self::upgrade_then(&weak, |obj| {
                let Some(meld_buffer) = buffer.downcast_ref() else { return };
                let text = buffer.text(start, end, false).unwrap_or_default();
                obj.imp().lines_removed.set(end.line() - start.line());
                let action = BufferAction::deletion(meld_buffer, pane, start.offset(), &text);
                obj.undo_sequence().add_action(action);
            });
        });
        let weak = self.downgrade();
        let after_insert = buffer.connect_local("insert-text", true, move |args| {
            let end = args[1].get::<TextIter>().ok()?.line();
            let obj = weak.upgrade()?;
            let start = obj.imp().insertion_line.get();
            guard(|| obj.after_text_modified(pane, start, end - start));
            None
        });
        let weak = self.downgrade();
        let after_delete = buffer.connect_local("delete-range", true, move |args| {
            let start = args[1].get::<TextIter>().ok()?.line();
            let obj = weak.upgrade()?;
            let removed = obj.imp().lines_removed.take();
            guard(|| obj.after_text_modified(pane, start, -removed));
            None
        });
        let weak = self.downgrade();
        let cursor = buffer.connect_cursor_position_notify(move |_| {
            Self::upgrade_then(&weak, |obj| obj.update_cursor(pane, false));
        });
        let handlers = [insert, delete, after_insert, after_delete, cursor];
        let handlers = handlers.into_iter().map(|h| (buffer.clone(), h));
        self.imp().buffer_handlers.borrow_mut().extend(handlers);
    }

    fn after_text_modified(&self, pane: usize, start: i32, size_change: i32) {
        if self.num_panes() < 2 {
            return;
        }
        // The comparison is not updated while there are pinned lines.
        if self.syncpoints().borrow().valid_points().is_empty() && pane < self.num_panes() {
            self.update_lines(usize::MAX);
            let changes = {
                let lines = self.imp().lines.get().expect("set by the constructor");
                let keys: Vec<_> = self.panes().map(|p| lines[p].keys()).collect();
                let keys: Vec<&[LineKey]> = keys.iter().map(|k| &k[..]).collect();
                let mut differ = self.imp().differ.borrow_mut();
                differ.change_sequence(pane, start.into(), size_change.into(), &keys)
            };
            self.on_diffs_changed(changes);
        }
        if let Some(pane) = self.focused_pane() {
            self.update_cursor(pane, true);
        }
    }

    /// Read lines that have changed, at most `max_lines` of each pane.  Returns whether all have
    /// been read.
    fn update_lines(&self, max_lines: usize) -> bool {
        if self.num_panes() < 2 {
            return true;
        }
        let filters: Vec<Regex> = {
            let filters = self.imp().text_filters.borrow();
            filters.iter().filter(|f| f.active).filter_map(|f| f.filter.clone()).collect()
        };
        let lines = self.imp().lines.get().expect("set by the constructor");
        let updates: Vec<_> = self.panes().map(|p| lines[p].update(&filters, max_lines)).collect();
        let has_failed = updates.iter().any(|u| u.filter_failed);
        if has_failed && !self.imp().warned_bad_comparison.replace(true) {
            error_dialog(
                &tr("Comparison results will be inaccurate"),
                &tr("A filter changed the number of lines in the file, which is unsupported. \
                    The comparison will not be accurate."),
            );
        }
        updates.iter().all(|u| u.is_complete)
    }

    // Comparing

    /// Forget the current comparison.
    pub(super) fn prepare_comparison(&self) {
        self.disconnect_buffer_handlers();
        let changes = self.imp().differ.borrow_mut().clear();
        self.on_diffs_changed(changes);
        for lines in self.imp().lines.get().expect("set by the constructor") {
            lines.clear_cache();
        }
        for pane in 0..3 {
            let buffer = self.buffer(pane);
            let (start, end) = buffer.bounds();
            buffer.remove_tag_by_name("inline", &start, &end);
        }
        for area in &self.widgets().msgarea_mgr {
            if matches!(area.msg_id(), Some(MSG_SAME | MSG_SLOW_HIGHLIGHT)) {
                area.clear();
            }
        }
    }

    /// Compare the texts that are in the buffers again.
    pub(super) fn refresh_comparison(&self) {
        self.prepare_comparison();
        self.redraw();
        self.imp().base.scheduler.add_coroutine(Self::diff_files(self.downgrade(), true));
    }

    /// Compare texts after they have been loaded.
    pub(super) fn schedule_comparison(&self) {
        let weak = self.downgrade();
        self.imp().base.scheduler.add_coroutine(async move {
            if weak.upgrade().is_some_and(|o| o.imp().mode.get() == FileComparisonMode::AutoMerge) {
                Self::merge_files(weak.clone()).await;
            }
            Self::diff_files(weak.clone(), false).await;
            Self::upgrade_then(&weak, |obj| {
                let view = obj.view(usize::from(obj.num_panes() > 1));
                let window_is_shown = view.toplevel().is_some_and(|w| w.is_mapped());
                if window_is_shown && !view.is_mapped() {
                    // The original also takes the focus from another tab, and what the user types
                    // there then goes to this one.
                    obj.imp().needs_focus.set(true);
                } else {
                    view.grab_focus();
                }
            });
        });
    }

    fn task_status(&self, text: &str) -> Step {
        Step::Status(text.replacen("%s", &self.imp().label_text.borrow(), 1))
    }

    /// Find the differences between the texts of the buffers.
    async fn compute_differences(
        weak: &glib::WeakRef<Self>,
    ) -> Option<(Arc<Vec<Vec<LineKey>>>, Diffs)> {
        loop {
            while !weak.upgrade()?.update_lines(LINES_PER_STEP) {
                pause(Step::More).await;
            }
            let (texts, syncpoints) = {
                let obj = weak.upgrade()?;
                let lines = obj.imp().lines.get()?;
                let texts: Vec<_> = obj.panes().map(|p| lines[p].keys().to_vec()).collect();
                (Arc::new(texts), obj.syncpoint_lines())
            };
            let diffs = compute_in_thread(texts.clone(), syncpoints).await?;
            let obj = weak.upgrade()?;
            obj.update_lines(usize::MAX);
            let lines = obj.imp().lines.get()?;
            // The texts can have been changed by an action in the meantime.
            if obj.panes().zip(&*texts).all(|(pane, text)| lines[pane].keys()[..] == text[..]) {
                return Some((texts, diffs));
            }
        }
    }

    /// Replace the middle text with the result of merging all of them.
    async fn merge_files(weak: glib::WeakRef<Self>) {
        let Some(status) = weak.upgrade().map(|o| o.task_status(&tr("[%s] Merging files"))) else {
            return;
        };
        pause(status).await;
        let Some((texts, diffs)) = Self::compute_differences(&weak).await else { return };
        Self::upgrade_then(&weak, |obj| {
            let mut differ = Differ::new_auto_merge(true);
            let texts: Vec<&[LineKey]> = texts.iter().map(|t| &t[..]).collect();
            differ.set_diffs(&texts, diffs);
            let count = obj.buffer(1).line_count().into();
            let (text, unresolved) =
                Texts::new(obj).with_lines(|line| merge_3_files(&differ, line, count, true));
            if let Some(auto) = &mut obj.imp().differ.borrow_mut().auto {
                auto.unresolved = unresolved;
            }
            obj.buffer(1).set_text(&text);
            obj.recompute_label();
        });
    }

    async fn diff_files(weak: glib::WeakRef<Self>, refresh: bool) {
        let label = tr("[%s] Computing differences");
        let Some(status) = weak.upgrade().map(|o| o.task_status(&label)) else { return };
        pause(status).await;
        let Some((texts, diffs)) = Self::compute_differences(&weak).await else { return };
        Self::upgrade_then(&weak, |obj| {
            let texts: Vec<&[LineKey]> = texts.iter().map(|t| &t[..]).collect();
            let changes = {
                let mut differ = obj.imp().differ.borrow_mut();
                differ.ignore_blanks = obj.ignore_blank_lines();
                differ.syncpoints = obj.syncpoint_lines();
                differ.set_diffs(&texts, diffs)
            };
            obj.on_diffs_changed(changes);
            obj.show_comparison(refresh);
        });
    }

    /// Update everything after the texts have been compared.
    fn show_comparison(&self, refresh: bool) {
        if !refresh {
            for pane in 0..3 {
                let buffer = self.buffer(pane);
                buffer.place_cursor(&buffer.start_iter());
            }
            let (chunk, _, next) = self.imp().differ.borrow().locate_chunk(1, 0);
            if let Some(target) = chunk.or(next) {
                let weak = self.downgrade();
                self.imp().base.scheduler.add_once_at_front(move || {
                    Self::upgrade_then(&weak, |obj| obj.go_to_chunk(Some(target), None, true));
                });
            }
        }
        self.redraw();
        self.connect_buffer_handlers();
        self.update_merge_actions();
        // The focus was lost when the views became insensitive.
        if let Some(pane) = self.imp().cursor.get().pane {
            self.on_focus_in(pane);
        }

        let mut languages: Vec<_> = self
            .panes()
            .map(|p| self.buffer(p).data().gfile().and_then(|f| language_from_file(&f)))
            .collect();
        // With only one known language, all files are assumed to be in it.
        let known: Vec<_> = languages.iter().flatten().cloned().collect();
        if !known.is_empty() && all_same(&known) {
            languages.fill(Some(known[0].clone()));
        }
        for (pane, language) in languages.iter().enumerate() {
            self.buffer(pane).set_language(language.as_ref());
        }
    }

    // Showing the differences

    pub(super) fn on_diffs_changed(&self, changes: ChunkChanges) {
        {
            let differ = self.imp().differ.borrow();
            for pane in self.panes() {
                self.widgets().chunkmap[pane].set_chunks(differ.single_changes(pane).collect());
            }
            for gutter in &self.widgets().actiongutter {
                let find = |view: Option<crate::sourceview::MeldSourceView>| {
                    self.widgets().textview.iter().position(|v| Some(v) == view.as_ref())
                };
                let panes = (find(gutter.source_view()), find(gutter.target_view()));
                if let (Some(from), Some(to)) = panes {
                    gutter.set_chunks(differ.pair_changes(from, to).collect());
                }
            }
        }

        // The parts of a change that are replaced, with the pane beside the middle one.
        let replacements = |chunks: &MergedChunk| {
            let is_replace = |c: &DiffChunk| c.tag == Tag::Replace;
            [(0, chunks.0.filter(is_replace)), (2, chunks.1.filter(is_replace))]
                .into_iter()
                .filter_map(|(pane, chunk)| Some((pane, chunk?)))
        };
        let tags: [Option<TextTag>; 3] =
            std::array::from_fn(|p| self.buffer(p).tag_table().and_then(|t| t.lookup("inline")));

        let mut removed: Vec<_> = changes.removed.into_iter().collect();
        removed.sort_by_key(merged_chunk_order);
        for (pane, chunk) in removed.iter().flat_map(replacements) {
            for (pane, start, end) in
                [(1, chunk.start_a, chunk.end_a), (pane, chunk.start_b, chunk.end_b)]
            {
                let buffer = self.buffer(pane);
                let (start, end) = chunk_iters(&buffer, start, end);
                if let Some(tag) = &tags[pane] {
                    buffer.remove_tag(tag, &start, &end);
                }
            }
        }

        let modified = changes.modified;
        let mut added: Vec<_> = changes.added.into_iter().chain(modified).collect();
        added.sort_by_key(merged_chunk_order);
        let mut is_incomplete = false;
        for chunks in added {
            for (pane, chunk) in replacements(&chunks) {
                is_incomplete |= !self.highlight_inline(pane, chunk, Some(chunks) == modified);
            }
        }
        if is_incomplete {
            self.prompt_long_highlighting();
        }
        let count = self.imp().differ.borrow().diff_count();
        if let Some(matcher) = &*self.imp().inline_matcher.borrow() {
            matcher.clean(count);
        }
        self.update_merge_actions();
        self.show_identical_messages();
    }

    /// Highlight the characters that differ in a change between the middle and another pane.
    ///
    /// Returns false if it is too large, and only highlighted as a whole.
    fn highlight_inline(&self, pane: usize, chunk: DiffChunk, clear: bool) -> bool {
        let sides = [(1, chunk.start_a, chunk.end_a), (pane, chunk.start_b, chunk.end_b)].map(
            |(pane, start, end)| {
                let buffer = self.buffer(pane);
                let (start, end) = chunk_iters(&buffer, start, end);
                (pane, buffer, start, end)
            },
        );
        let length: i32 =
            sides.iter().map(|(_, _, start, end)| end.offset() - start.offset()).sum();
        if length > INLINE_LIMIT && !self.imp().force_highlight.get() {
            for (_, buffer, start, end) in &sides {
                buffer.apply_tag_by_name("inline", start, end);
            }
            return false;
        }
        let texts = sides.each_ref().map(|(_, buffer, start, end)| {
            // The whole text, because line ends are compared as well.
            buffer.text(start, end, false).map(String::from).unwrap_or_default()
        });
        let part = |i: usize| {
            let (pane, buffer, start, end) = &sides[i];
            let start = buffer.create_mark(None, start, true)?;
            let end = buffer.create_mark(None, end, true)?;
            Some(InlinePart { pane: *pane, start, end, text: LineKey::new(&texts[i]) })
        };
        let (Some(first), Some(second)) = (part(0), part(1)) else { return true };
        let weak = self.downgrade();
        let apply = move |matches: &[DiffChunk]| {
            Self::upgrade_then(&weak, |obj| {
                guard(|| obj.apply_inline([first, second], &chunk, clear, matches));
            });
        };
        let [text1, textn] = texts;
        if let Some(matcher) = &*self.imp().inline_matcher.borrow() {
            matcher.compare(text1, textn, apply);
        }
        true
    }

    /// Show the result for a change, if it is still the same.
    fn apply_inline(
        &self,
        parts: [InlinePart; 2],
        chunk: &DiffChunk,
        clear: bool,
        matches: &[DiffChunk],
    ) {
        let sides = parts.each_ref().map(|part| {
            let buffer = self.buffer(part.pane);
            let (start, end) = (buffer.iter_at_mark(&part.start), buffer.iter_at_mark(&part.end));
            buffer.delete_mark(&part.start);
            buffer.delete_mark(&part.end);
            (buffer, start, end)
        });
        if !self.imp().differ.borrow().has_chunk(parts[1].pane, chunk) {
            return;
        }
        for (part, (buffer, start, end)) in parts.iter().zip(&sides) {
            let text = buffer.text(start, end, false).unwrap_or_default();
            if LineKey::new(&text) != part.text {
                return;
            }
        }
        if clear {
            for (buffer, start, end) in &sides {
                buffer.remove_tag_by_name("inline", start, end);
            }
        }

        let [length_a, length_b] =
            sides.each_ref().map(|(_, start, end)| i64::from(end.offset() - start.offset()));
        let is_different = |m: &&DiffChunk| {
            if m.tag != Tag::Equal {
                return true;
            }
            let is_start = m.start_a == 0 && m.start_b == 0;
            let is_end = m.end_a == length_a && m.end_b == length_b;
            // Short equal parts between differences would only be confusing.
            !(is_start || is_end) && (m.end_a - m.start_a < 3 || m.end_b - m.start_b < 3)
        };
        for m in matches.iter().filter(is_different) {
            let ranges = [(m.start_a, m.end_a), (m.start_b, m.end_b)];
            for ((buffer, start, _), range) in sides.iter().zip(ranges) {
                let mut from = buffer.iter_at_offset(start.offset() + range.0 as i32);
                let mut to = buffer.iter_at_offset(start.offset() + range.1 as i32);
                // Highlight whole characters, not only a combining accent.
                if !from.is_cursor_position() {
                    from.backward_cursor_position();
                }
                if !to.is_cursor_position() {
                    to.forward_cursor_position();
                }
                buffer.apply_tag_by_name("inline", &from, &to);
            }
        }
    }

    /// Connect the buttons of a message that is shown in all panes: hide it, or do something.
    pub(super) fn connect_message(&self, message: &gtk::InfoBar, accept: impl Fn(&Self) + 'static) {
        let weak = self.downgrade();
        message.connect_response(move |_, response| {
            Self::upgrade_then(&weak, |obj| {
                for area in &obj.widgets().msgarea_mgr {
                    area.clear();
                }
                if response == ResponseType::Ok {
                    accept(obj);
                }
            });
        });
        message.show_all();
    }

    fn prompt_long_highlighting(&self) {
        for (pane, area) in self.widgets().msgarea_mgr.iter().enumerate() {
            let message = area.new_from_text_and_icon(
                &tr("Change highlighting incomplete"),
                Some(&tr("Some changes were not highlighted because they were too \
                    large. You can force Oxymeld to take longer to highlight \
                    larger changes, though this may be slow.")),
                None,
            );
            area.set_msg_id(MSG_SLOW_HIGHLIGHT);
            message.add_button(&tr("Hi_de"), ResponseType::Close);
            // Only one button can have the key.
            let label = if pane == 0 { tr("_Keep highlighting") } else { tr("Keep highlighting") };
            message.add_button(&label, ResponseType::Ok);
            self.connect_message(&message, |obj| {
                obj.imp().force_highlight.set(true);
                obj.refresh_comparison();
            });
        }
    }

    /// Tell the user if there are no differences, or if a file is compared to itself.
    fn show_identical_messages(&self) {
        let areas = &self.widgets().msgarea_mgr;
        let mut seen = Vec::new();
        for pane in 0..3 {
            let buffer = self.buffer(pane);
            let data = buffer.data();
            if data.gfile().is_none() {
                continue;
            }
            let id = data.file_id();
            if seen.contains(&id) {
                let label = markup_escape_text(&data.label());
                let primary = tr("File {} is being compared to itself").replacen("{}", &label, 1);
                for area in &areas[..self.num_panes()] {
                    area.add_dismissable_msg("dialog-warning-symbolic", &primary, "", areas);
                }
                return;
            }
            seen.push(id);
        }

        if !self.imp().differ.borrow().sequences_identical() {
            for area in areas.iter().filter(|a| a.msg_id() == Some(MSG_SAME)) {
                area.clear();
            }
            return;
        }
        if self.num_panes() == 1 || areas.iter().any(|a| a.has_message()) {
            return;
        }
        let has_filters = self.imp().text_filters.borrow().iter().any(|f| f.active);
        let buffers: Vec<_> = self.panes().map(|p| self.buffer(p)).collect();
        let newlines: Vec<_> = buffers
            .iter()
            .map(|b| sourceview4::prelude::FileExt::newline_type(&b.data().sourcefile()))
            .collect();
        let (mut primary, mut secondary) = (tr("Files are identical"), None);
        if has_filters {
            secondary = Some(tr("Text filters are being used, and may \
                be masking differences between files. \
                Would you like to compare the unfiltered files?"));
        } else if !all_same(&newlines) {
            primary = tr("Files differ in line endings only");
            let lines: Vec<String> = buffers
                .iter()
                .zip(&newlines)
                .map(|(buffer, &newline)| {
                    let label = markup_escape_text(&buffer.data().label());
                    format!("\t{label}: {}", newline_label(newline))
                })
                .collect();
            let text = tr("Files are identical except for differing line endings:\n%s");
            secondary = Some(text.replacen("%s", &lines.join("\n"), 1));
        }
        for (pane, area) in areas.iter().enumerate() {
            let message = area.new_from_text_and_icon(&primary, secondary.as_deref(), None);
            area.set_msg_id(MSG_SAME);
            // Only one button can have the key.
            let label = if pane == 0 { tr("Hi_de") } else { tr("Hide") };
            message.add_button(&label, ResponseType::Close);
            if has_filters {
                message.add_button(&tr("Show without filters"), ResponseType::Ok);
            }
            self.connect_message(&message, |obj| {
                obj.imp().text_filters.borrow_mut().clear();
                obj.refresh_comparison();
            });
        }
    }
}
