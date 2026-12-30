//! Walking through tree models; a port of `meld/treehelpers.py`.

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

/// The next row in the order in which a fully expanded tree shows them.
pub fn next_row(model: &impl IsA<Model>, row: &TreeIter) -> Option<TreeIter> {
    if let Some(child) = model.iter_children(Some(row)) {
        return Some(child);
    }
    let mut row = row.clone();
    loop {
        let next = row.clone();
        if model.iter_next(&next) {
            return Some(next);
        }
        row = model.iter_parent(&row)?;
    }
}

/// The previous row in the order in which a fully expanded tree shows them.
pub fn previous_row(model: &impl IsA<Model>, row: &TreeIter) -> Option<TreeIter> {
    let mut previous = row.clone();
    if !model.iter_previous(&previous) {
        return model.iter_parent(row);
    }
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
