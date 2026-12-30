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

//! Lines that the user has pinned to each other; the `Syncpoints` of `meld/filediff.py`.

/// What can be done with synchronization points on the current line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncpointAction {
    /// Move the point without a partner to this line.
    Move,
    /// Remove the point on this line.
    Delete,
    /// Add the partner of points in other panes.
    Match,
    /// Add a new point without a partner.
    Add,
    Disabled,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PaneState {
    /// All points have partners.
    Matched,
    /// Another pane has a point more.
    Short,
    /// This pane has a point without a partner.
    Dangling,
}

type LineOf<P> = Box<dyn Fn(usize, &P) -> i64>;

/// The points of all panes, of type `P`; `line(pane, point)` gives a point's line.
pub struct Syncpoints<P> {
    points: Vec<Vec<P>>,
    line: LineOf<P>,
}

impl<P: Clone> Syncpoints<P> {
    pub fn new(num_panes: usize, line: impl Fn(usize, &P) -> i64 + 'static) -> Self {
        Syncpoints { points: vec![Vec::new(); num_panes], line: Box::new(line) }
    }

    pub fn add(&mut self, pane: usize, point: P) {
        if self.pane_state(pane) == PaneState::Dangling {
            self.points[pane].pop();
        }
        self.points[pane].push(point);
        let count = self.points[0].len();
        if self.points.iter().all(|p| p.len() == count) {
            for (pane, points) in self.points.iter_mut().enumerate() {
                points.sort_by_key(|point| (self.line)(pane, point));
            }
        }
    }

    /// Remove the point on the line of `cursor`.
    /// Returns whether there was a point to remove.
    pub fn remove(&mut self, pane: usize, cursor: &P) -> bool {
        let line = (self.line)(pane, cursor);
        let index = self.points[pane].iter().position(|p| (self.line)(pane, p) == line);
        match (self.pane_state(pane), index) {
            (PaneState::Matched, Some(index)) => {
                for points in &mut self.points {
                    points.remove(index);
                }
                true
            }
            (PaneState::Dangling, _) => self.points[pane].pop().is_some(),
            _ => false,
        }
    }

    pub fn clear(&mut self) {
        self.points.iter_mut().for_each(Vec::clear);
    }

    pub fn points(&self, pane: usize) -> &[P] {
        &self.points[pane]
    }

    /// The points that have partners in all panes, one element per pane.
    pub fn valid_points(&self) -> Vec<Vec<P>> {
        let count = self.points.iter().map(Vec::len).min().unwrap_or(0);
        (0..count).map(|i| self.points.iter().map(|p| p[i].clone()).collect()).collect()
    }

    fn pane_state(&self, pane: usize) -> PaneState {
        let lengths = || self.points.iter().map(Vec::len);
        let (min, max) = (lengths().min(), lengths().max());
        if min == max {
            PaneState::Matched
        } else if Some(self.points[pane].len()) == min {
            PaneState::Short
        } else {
            PaneState::Dangling
        }
    }

    pub fn action(&self, pane: usize, cursor: &P) -> SyncpointAction {
        let line = (self.line)(pane, cursor);
        let points = &self.points[pane];
        let is_on_line = |p: &P| (self.line)(pane, p) == line;
        match self.pane_state(pane) {
            PaneState::Short => SyncpointAction::Match,
            PaneState::Matched if points.iter().any(is_on_line) => SyncpointAction::Delete,
            PaneState::Matched => SyncpointAction::Add,
            PaneState::Dangling if points.last().is_some_and(is_on_line) => SyncpointAction::Delete,
            PaneState::Dangling if points.iter().any(is_on_line) => SyncpointAction::Disabled,
            PaneState::Dangling => SyncpointAction::Move,
        }
    }
}
