//! The lines of a buffer in the form that is compared; `BufferLines` of `meld/meldbuffer.py`.
//!
//! Only hashes of the lines are kept, not another copy of the text.

use crate::buffer::MeldBuffer;
use gtk::glib;
use gtk::prelude::*;
use meld_core::line::LineKey;
use pyre::misc::{apply_text_filters, FilterError};
use pyre::Regex;
use std::cell::{Cell, Ref, RefCell};
use std::ops::Range;
use std::rc::Rc;

#[derive(Default)]
struct State {
    keys: Vec<LineKey>,
    /// Lines whose keys are out of date
    stale: Range<usize>,
}

impl State {
    /// Replace the lines `old` by `count` lines that have not been read yet.
    fn splice(&mut self, old: Range<usize>, count: usize) {
        let end = old.end.min(self.keys.len());
        let start = old.start.min(end);
        self.keys.splice(start..end, std::iter::repeat_n(LineKey::EMPTY, count));
        let moved = |line: usize| if line >= end { line + start + count - end } else { line };
        self.stale = if self.stale.is_empty() {
            start..start + count
        } else {
            self.stale.start.min(start)..moved(self.stale.end).max(start + count)
        };
    }

    fn clear(&mut self, count: usize) {
        self.keys.clear();
        self.keys.resize(count, LineKey::EMPTY);
        self.stale = 0..count;
    }
}

pub struct BufferLines {
    buffer: MeldBuffer,
    state: RefCell<State>,
}

/// The result of one step of [`BufferLines::update`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Update {
    pub is_complete: bool,
    /// A filter would have changed the number of lines, and was not applied.
    pub filter_failed: bool,
}

/// Split text into lines where GtkTextBuffer does, without the line ends.
pub fn split_lines(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = Some(text);
    std::iter::from_fn(move || {
        let text = rest?;
        // U+2029 is the only separator of more than one byte.
        let mut from = 0;
        while let Some(i) = text.as_bytes()[from..]
            .iter()
            .position(|b| matches!(b, b'\n' | b'\r' | 0xE2))
            .map(|i| from + i)
        {
            let end = &text[i..];
            let length = if end.starts_with("\r\n") {
                2
            } else if end.starts_with(['\n', '\r']) {
                1
            } else if end.starts_with('\u{2029}') {
                3
            } else {
                from = i + 1;
                continue;
            };
            rest = Some(&end[length..]);
            return Some(&text[..i]);
        }
        rest = None;
        Some(text)
    })
}

impl BufferLines {
    pub fn new(buffer: &MeldBuffer) -> Rc<Self> {
        let lines = Rc::new(BufferLines { buffer: buffer.clone(), state: RefCell::default() });
        lines.clear_cache();

        let first_line = Rc::new(Cell::new(0));
        buffer.connect_insert_text(glib::clone!(@strong first_line => move |_, iter, _| {
            first_line.set(iter.line() as usize);
        }));
        let weak = Rc::downgrade(&lines);
        buffer.connect_local("insert-text", true, move |args| {
            let end = args[1].get::<gtk::TextIter>().ok()?.line() as usize;
            let start = first_line.get().min(end);
            weak.upgrade()?.state.borrow_mut().splice(start..start + 1, end + 1 - start);
            None
        });
        let weak = Rc::downgrade(&lines);
        buffer.connect_delete_range(move |_, start, end| {
            let Some(lines) = weak.upgrade() else { return };
            let lines_removed = start.line() as usize..end.line() as usize + 1;
            lines.state.borrow_mut().splice(lines_removed, 1);
        });
        lines
    }

    /// Read all lines again at the next update, for example because the filters are others.
    pub fn clear_cache(&self) {
        self.state.borrow_mut().clear(self.buffer.line_count() as usize);
    }

    fn line_text(&self, line: i32) -> glib::GString {
        let start = self.buffer.iter_at_line(line);
        let mut end = start;
        if !end.ends_line() {
            end.forward_to_line_end();
        }
        self.buffer.text(&start, &end, false).unwrap_or_default()
    }

    /// The hashes of the lines, as of the last complete update.
    pub fn keys(&self) -> Ref<'_, [LineKey]> {
        Ref::map(self.state.borrow(), |s| &s.keys[..])
    }

    /// Read at most `max_lines` lines that have changed.  Text that a filter matches is dimmed.
    pub fn update(&self, filters: &[Regex], max_lines: usize) -> Update {
        let count = self.buffer.line_count() as usize;
        let mut state = self.state.borrow_mut();
        if state.keys.len() != count {
            // Joining "\r" and "\n" can change the number of lines in unforeseen ways.
            state.clear(count);
        }
        let start = state.stale.start;
        let end = state.stale.end.min(start.saturating_add(max_lines));
        drop(state);

        let mut filter_failed = false;
        if start < end {
            let from = self.buffer.iter_at_line(start as i32);
            let to = self.buffer.iter_at_line_or_eof(end as i32);
            let text = self.buffer.text(&from, &to, false).unwrap_or_default();
            let table = self.buffer.tag_table();
            let dimmed = table.and_then(|t| t.lookup("dimmed"));
            if let Some(dimmed) = &dimmed {
                self.buffer.remove_tag(dimmed, &from, &to);
            }
            let has_next = end < count;
            let mut lines: Vec<&str> = split_lines(&text).collect();
            let single_lines: Vec<glib::GString>;
            if lines.len() == end - start + usize::from(has_next) {
                lines.truncate(end - start);
            } else {
                // GtkTextBuffer keeps "\r" and "\n" separate if they were inserted one by one.
                single_lines = (start..end).map(|line| self.line_text(line as i32)).collect();
                lines = single_lines.iter().map(|l| l.as_str()).collect();
            }
            let keys: Vec<LineKey> = lines
                .into_iter()
                .enumerate()
                .map(|(i, line)| {
                    if filters.is_empty() {
                        return LineKey::new(line);
                    }
                    let (key, ranges, failed) = match apply_text_filters(line, filters) {
                        Ok(filtered) => (LineKey::new(&filtered.text), filtered.ranges, false),
                        Err(FilterError::Newline { ranges }) => (LineKey::new(line), ranges, true),
                        Err(FilterError::Match(error)) => {
                            glib::g_warning!("meld", "Text filter failed: {error}");
                            (LineKey::new(line), Vec::new(), false)
                        }
                    };
                    filter_failed |= failed;
                    for range in ranges {
                        let line = (start + i) as i32;
                        let at = |chars| self.buffer.iter_at_line_offset(line, chars as i32);
                        if let Some(dimmed) = &dimmed {
                            self.buffer.apply_tag(dimmed, &at(range.chars.0), &at(range.chars.1));
                        }
                    }
                    key
                })
                .collect();
            let mut state = self.state.borrow_mut();
            for (key, new) in state.keys[start..end].iter_mut().zip(keys) {
                *key = new;
            }
            state.stale.start = end;
        }
        Update { is_complete: self.state.borrow().stale.is_empty(), filter_failed }
    }
}
