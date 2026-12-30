// SPDX-FileCopyrightText: 2002-2006 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2011-2016 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/treehelpers.py` of Meld 3.24.1.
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

//! Walking through tree models; a port of `meld/treehelpers.py`.

use gtk::glib::translate::*;
use gtk::prelude::*;
use gtk::{TreeIter, TreePath};

type Model = gtk::TreeModel;

/// The row that gets the focus after the one at `path` has been deleted.
///
/// That is the row that is there now, or else the one before it, or else the parent.
pub fn refocus_deleted_path(model: &impl IsA<Model>, path: &TreePath) -> Option<TreePath> {
    let is_valid = |indices: &[i32]| model.iter(&TreePath::from_indicesv(indices)).is_some();
    let mut indices = path.indices();
    if indices.is_empty() {
        return None;
    }
    if is_valid(&indices) {
        return Some(path.clone());
    }
    let last = indices.len() - 1;
    while indices[last] > 0 {
        indices[last] -= 1;
        if is_valid(&indices) {
            return Some(TreePath::from_indicesv(&indices));
        }
    }
    while indices.pop().is_some() && !indices.is_empty() {
        if is_valid(&indices) {
            return Some(TreePath::from_indicesv(&indices));
        }
    }
    None
}

/// The row after this one in the same folder.
///
/// To be used in place of `TreeModelExt::iter_next`.  That one changes the row it gets, but takes
/// it by a shared reference, so that the compiler relies on it remaining the same: in optimised
/// programs the caller then goes on with the old row, forever.
pub fn next_sibling(model: &impl IsA<Model>, row: &TreeIter) -> Option<TreeIter> {
    let mut next = *row;
    let model = model.as_ref().to_glib_none();
    // SAFETY: both are valid, and GTK changes nothing but our own copy of the row.
    let found = unsafe { gtk::ffi::gtk_tree_model_iter_next(model.0, next.to_glib_none_mut().0) };
    (found != 0).then_some(next)
}

/// The row before this one in the same folder; see [`next_sibling`].
pub fn previous_sibling(model: &impl IsA<Model>, row: &TreeIter) -> Option<TreeIter> {
    let mut previous = *row;
    let (model, iter) = (model.as_ref().to_glib_none(), previous.to_glib_none_mut());
    // SAFETY: both are valid, and GTK changes nothing but our own copy of the row.
    let found = unsafe { gtk::ffi::gtk_tree_model_iter_previous(model.0, iter.0) };
    (found != 0).then_some(previous)
}

/// The next row in the order in which a fully expanded tree shows them.
pub fn next_row(model: &impl IsA<Model>, row: &TreeIter) -> Option<TreeIter> {
    if let Some(child) = model.iter_children(Some(row)) {
        return Some(child);
    }
    let mut row = *row;
    loop {
        if let Some(next) = next_sibling(model, &row) {
            return Some(next);
        }
        row = model.iter_parent(&row)?;
    }
}

/// The previous row in the order in which a fully expanded tree shows them.
pub fn previous_row(model: &impl IsA<Model>, row: &TreeIter) -> Option<TreeIter> {
    let Some(mut previous) = previous_sibling(model, row) else {
        return model.iter_parent(row);
    };
    while let n @ 1.. = model.iter_n_children(Some(&previous)) {
        previous = model.iter_nth_child(Some(&previous), n - 1)?;
    }
    Some(previous)
}

/// All rows after `row`.
pub fn rows_after<'a>(
    model: &'a impl IsA<Model>,
    row: &TreeIter,
) -> impl Iterator<Item = TreeIter> + 'a {
    std::iter::successors(next_row(model, row), move |row| next_row(model, row))
}

/// All rows before `row`, starting with the nearest one.
pub fn rows_before<'a>(
    model: &'a impl IsA<Model>,
    row: &TreeIter,
) -> impl Iterator<Item = TreeIter> + 'a {
    std::iter::successors(previous_row(model, row), move |row| previous_row(model, row))
}

/// The nearest rows before and after `path` for which `matches` is true.
pub fn previous_next_paths(
    model: &impl IsA<Model>,
    path: &TreePath,
    matches: impl Fn(&TreeIter) -> bool,
) -> (Option<TreePath>, Option<TreePath>) {
    let Some(start) = model.iter(path) else { return (None, None) };
    let previous = rows_before(model, &start).find(&matches);
    let next = rows_after(model, &start).find(&matches);
    (previous.and_then(|row| model.path(&row)), next.and_then(|row| model.path(&row)))
}
