// SPDX-FileCopyrightText: 2002-2006 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2010-2011 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/undo.py` of Meld 3.24.1.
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

//! Undo and redo over several buffers; a port of `meld/undo.py`.

use std::cell::RefCell;
use std::rc::Rc;

/// Something that can be undone.
pub trait UndoAction {
    /// The index of the buffer the action changes.
    fn buffer(&self) -> usize;
    fn undo(&self);
    fn redo(&self);
}

/// The counterpart of the signals of the Python class.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UndoEvent {
    CanUndo(bool),
    CanRedo(bool),
    /// The buffer has reached (true) or left (false) its saved state.
    Checkpointed(usize, bool),
}

enum Action<A> {
    Single(A),
    Group(Vec<Rc<Action<A>>>),
}

impl<A: UndoAction> Action<A> {
    fn buffer(&self) -> usize {
        match self {
            Action::Single(a) => a.buffer(),
            Action::Group(actions) => actions[0].buffer(),
        }
    }

    fn undo(&self, buffers: &mut Vec<usize>) {
        match self {
            Action::Single(a) => {
                a.undo();
                buffers.push(a.buffer());
            }
            Action::Group(actions) => actions.iter().rev().for_each(|a| a.undo(buffers)),
        }
    }

    fn redo(&self, buffers: &mut Vec<usize>) {
        match self {
            Action::Single(a) => {
                a.redo();
                buffers.push(a.buffer());
            }
            Action::Group(actions) => actions.iter().for_each(|a| a.redo(buffers)),
        }
    }
}

struct State<A> {
    actions: Vec<Rc<Action<A>>>,
    next_redo: usize,
    /// For each buffer the range of positions at which it is unmodified; no end means no limit.
    checkpoints: Vec<Option<(usize, Option<usize>)>>,
    /// Open groups, the innermost one last.
    groups: Vec<Vec<Rc<Action<A>>>>,
    busy: bool,
}

type Listener = Rc<dyn Fn(UndoEvent)>;

/// Operations that can be undone, on a fixed set of buffers.
///
/// All methods take `&self` and none of them holds a borrow while it calls an action or the
/// listener, since these change buffers, which calls back into this object.
pub struct UndoSequence<A> {
    state: RefCell<State<A>>,
    listener: RefCell<Option<Listener>>,
}

impl<A: UndoAction> UndoSequence<A> {
    pub fn new(num_buffers: usize) -> Self {
        UndoSequence {
            state: RefCell::new(State {
                actions: Vec::new(),
                next_redo: 0,
                checkpoints: vec![Some((0, None)); num_buffers],
                groups: Vec::new(),
                busy: false,
            }),
            listener: RefCell::new(None),
        }
    }

    pub fn set_listener(&self, f: impl Fn(UndoEvent) + 'static) {
        *self.listener.borrow_mut() = Some(Rc::new(f));
    }

    fn emit(&self, event: UndoEvent) {
        let listener = self.listener.borrow().clone();
        if let Some(listener) = listener {
            listener(event);
        }
    }

    /// Forget everything.
    pub fn clear(&self) {
        if self.can_undo() {
            self.emit(UndoEvent::CanUndo(false));
        }
        if self.can_redo() {
            self.emit(UndoEvent::CanRedo(false));
        }
        let mut state = self.state.borrow_mut();
        let old = std::mem::take(&mut state.actions);
        state.next_redo = 0;
        state.checkpoints.fill(Some((0, None)));
        state.groups.clear();
        state.busy = false;
        drop(state);
        drop(old);
    }

    pub fn can_undo(&self) -> bool {
        self.state.borrow().next_redo > 0
    }

    pub fn can_redo(&self) -> bool {
        let state = self.state.borrow();
        state.next_redo < state.actions.len()
    }

    /// Whether changes are being recorded, i.e. do not come from an undo or redo.
    pub fn is_recording(&self) -> bool {
        !self.state.borrow().busy
    }

    pub fn add_action(&self, action: A) {
        self.add(Rc::new(Action::Single(action)));
    }

    fn add(&self, action: Rc<Action<A>>) {
        {
            let mut state = self.state.borrow_mut();
            if state.busy {
                return;
            }
            if let Some(group) = state.groups.last_mut() {
                group.push(action);
                return;
            }
        }
        let buffer = action.buffer();
        if self.checkpointed(buffer) {
            {
                let mut state = self.state.borrow_mut();
                let next_redo = state.next_redo;
                if let Some(checkpoint) = &mut state.checkpoints[buffer] {
                    checkpoint.1 = Some(next_redo);
                }
            }
            self.emit(UndoEvent::Checkpointed(buffer, false));
        } else {
            // Going back to before the checkpoint and changing something there makes the
            // checkpoint unreachable.
            let mut state = self.state.borrow_mut();
            if state.checkpoints[buffer].is_some_and(|(start, _)| start > state.next_redo) {
                state.checkpoints[buffer] = None;
            }
        }
        let (could_undo, could_redo) = (self.can_undo(), self.can_redo());
        {
            let mut state = self.state.borrow_mut();
            let next_redo = state.next_redo;
            state.actions.truncate(next_redo);
            state.actions.push(action);
            state.next_redo += 1;
        }
        if !could_undo {
            self.emit(UndoEvent::CanUndo(true));
        }
        if could_redo {
            self.emit(UndoEvent::CanRedo(false));
        }
    }

    /// Undo an action.  Returns the buffers that were changed.
    pub fn undo(&self) -> Vec<usize> {
        if !self.can_undo() {
            return Vec::new();
        }
        let could_redo = self.can_redo();
        let changed = self.step(true);
        if !self.can_undo() {
            self.emit(UndoEvent::CanUndo(false));
        }
        if !could_redo {
            self.emit(UndoEvent::CanRedo(true));
        }
        self.after_step(&changed)
    }

    /// Redo an action.  Returns the buffers that were changed.
    pub fn redo(&self) -> Vec<usize> {
        if !self.can_redo() {
            return Vec::new();
        }
        let could_undo = self.can_undo();
        let changed = self.step(false);
        if !could_undo {
            self.emit(UndoEvent::CanUndo(true));
        }
        if !self.can_redo() {
            self.emit(UndoEvent::CanRedo(false));
        }
        self.after_step(&changed)
    }

    /// Returns the buffer the action belongs to and all the changed buffers.
    fn step(&self, undo: bool) -> (usize, Vec<usize>) {
        let action = {
            let mut state = self.state.borrow_mut();
            state.busy = true;
            state.actions[state.next_redo - usize::from(undo)].clone()
        };
        let buffer = action.buffer();
        if self.checkpointed(buffer) {
            self.emit(UndoEvent::Checkpointed(buffer, false));
        }
        let mut changed = Vec::new();
        if undo {
            self.state.borrow_mut().next_redo -= 1;
            action.undo(&mut changed);
        } else {
            self.state.borrow_mut().next_redo += 1;
            action.redo(&mut changed);
        }
        self.state.borrow_mut().busy = false;
        (buffer, changed)
    }

    fn after_step(&self, (buffer, changed): &(usize, Vec<usize>)) -> Vec<usize> {
        if self.checkpointed(*buffer) {
            self.emit(UndoEvent::Checkpointed(*buffer, true));
        }
        changed.clone()
    }

    /// Remember that the buffer now has the content of its file.
    pub fn checkpoint(&self, buffer: usize) {
        {
            let mut state = self.state.borrow_mut();
            let len = state.actions.len();
            let mut start = state.next_redo;
            while start > 0 && state.actions[start - 1].buffer() != buffer {
                start -= 1;
            }
            let mut end = state.next_redo;
            while end + 1 < len && state.actions[end + 1].buffer() != buffer {
                end += 1;
            }
            state.checkpoints[buffer] = Some((start, (end != len).then_some(end)));
        }
        self.emit(UndoEvent::Checkpointed(buffer, true));
    }

    pub fn checkpointed(&self, buffer: usize) -> bool {
        let state = self.state.borrow();
        state.checkpoints[buffer].is_some_and(|(start, end)| {
            start <= state.next_redo && state.next_redo <= end.unwrap_or(state.actions.len())
        })
    }

    /// Combine all actions up to the matching [`Self::end_group`] into one.
    pub fn begin_group(&self) {
        let mut state = self.state.borrow_mut();
        if !state.busy {
            state.groups.push(Vec::new());
        }
    }

    /// End a group.  Without a matching [`Self::begin_group`] this does nothing.
    pub fn end_group(&self) {
        let group = {
            let mut state = self.state.borrow_mut();
            if state.busy {
                return;
            }
            state.groups.pop()
        };
        match group {
            Some(mut group) if group.len() == 1 => self.add(group.remove(0)),
            Some(group) if !group.is_empty() => self.add(Rc::new(Action::Group(group))),
            _ => {}
        }
    }

    /// Forget (but do not undo) the actions of the innermost group.
    pub fn abort_group(&self) {
        let mut state = self.state.borrow_mut();
        if !state.busy {
            state.groups.pop();
        }
    }

    pub fn in_grouped_action(&self) -> bool {
        !self.state.borrow().groups.is_empty()
    }
}
