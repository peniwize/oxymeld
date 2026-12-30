// SPDX-FileCopyrightText: 2002-2006 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2011-2016 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/tree.py` and `meld/treehelpers.py` of Meld 3.24.1.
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

//! What the folder comparison and the version control view have in common; a port of
//! `meld/tree.py` and `meld/treehelpers.py`.
//!
//! The rows are objects that remain valid when the tree around them changes.  All panes show the
//! same rows through one list, so that a folder is expanded in all of them.

use crate::style::colour_lookup_with_fallback;
use gtk::gdk::RGBA;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gio, glib, pango};
use oxymeld_vc::ospath::{basename, isdir};
use std::cell::{Cell, OnceCell, RefCell};
use std::ffi::{OsStr, OsString};
use std::rc::Rc;

pub use oxymeld_vc::State;

/// The timestamp of a file that does not exist
pub const MISSING_TIMESTAMP: f64 = -2147483648.0;

/// What a row shows in one pane.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pane {
    /// The file; also set if it is missing in this pane.  None in rows with a message.
    pub path: Option<Box<OsStr>>,
    /// None as long as nothing is shown
    pub state: Option<State>,
    /// Markup to show in place of the name of the file
    pub text: Option<Box<str>>,
    pub is_dir: bool,
    /// Shown in place of the icon for the state
    pub icon: Option<&'static str>,
    /// Whether the file is newer than those in the other panes
    pub is_newest: bool,
    /// Whether the user has marked it, to compare it with another one
    pub is_marked: bool,
    /// Only the folder comparison uses these.  -1 is for a missing file.
    pub size: i64,
    pub time: f64,
    pub mode: i32,
}

impl Pane {
    pub fn for_path(path: &OsStr) -> Self {
        Pane { path: Some(path.into()), ..Default::default() }
    }

    /// Show the name of the file, or `text` (markup), in the way for `state`.
    pub fn set_state(&mut self, state: State, is_dir: bool, text: Option<&str>) {
        self.state = Some(state);
        self.is_dir = is_dir;
        self.text = text.map(Into::into);
        self.icon = None;
    }

    pub fn set_missing_details(&mut self) {
        (self.size, self.time, self.mode) = (-1, MISSING_TIMESTAMP, -1);
    }

    pub fn emblem(&self) -> Option<&'static str> {
        match self.state {
            Some(State::NonExist) => None,
            _ if self.is_marked => Some("emblem-default-symbolic"),
            _ => self.is_newest.then_some("emblem-new"),
        }
    }

    /// The text of the row, as markup.
    pub fn markup(&self) -> Option<String> {
        self.state?;
        match (&self.text, &self.path) {
            (Some(text), _) => Some(text.to_string()),
            (None, Some(path)) => {
                let name = basename(path);
                Some(glib::markup_escape_text(&name.to_string_lossy()).into())
            }
            (None, None) => None,
        }
    }

    /// The panes of a row for a folder without entries.  `text` is markup.
    pub fn empty_row(panes: usize, text: &str) -> Vec<Pane> {
        let mut pane = Pane::default();
        pane.set_state(State::Empty, false, Some(text));
        vec![pane; panes]
    }

    /// The panes of a row with an error message (plain text) in one of them.
    pub fn error_row(panes: usize, message: &str, pane: usize) -> Vec<Pane> {
        let mut empty = Pane { state: Some(State::Error), ..Default::default() };
        empty.set_missing_details();
        let mut panes = vec![empty; panes];
        if let Some(pane) = panes.get_mut(pane) {
            // The original does not escape it, so that texts with "&" or "<" are not shown.
            let text = glib::markup_escape_text(message);
            pane.set_state(State::Error, false, Some(&text));
        }
        panes
    }
}

/// How the text for a state looks.
#[derive(Clone, Copy, Debug)]
pub struct TextStyle {
    pub foreground: Option<RGBA>,
    pub style: pango::Style,
    pub weight: pango::Weight,
    pub strikethrough: bool,
}

impl TextStyle {
    /// Give the style to a text, which is markup.
    ///
    /// A label that gets the style as attributes keeps the old colour when the new style has none.
    pub fn apply(&self, markup: &str) -> String {
        let mut attributes = String::new();
        if let Some(colour) = self.foreground {
            let part = |x: f32| (x * 255.0).round() as u8;
            let (r, g, b) = (part(colour.red()), part(colour.green()), part(colour.blue()));
            attributes += &format!(" foreground=\"#{r:02x}{g:02x}{b:02x}\"");
        }
        if self.style == pango::Style::Italic {
            attributes += " style=\"italic\"";
        }
        if self.weight == pango::Weight::Bold {
            attributes += " weight=\"bold\"";
        }
        if self.strikethrough {
            attributes += " strikethrough=\"true\"";
        }
        format!("<span{attributes}>{markup}</span>")
    }
}

/// The colours of the current style scheme
pub struct Colours {
    unknown: RGBA,
    new: RGBA,
    modified: RGBA,
    deleted: RGBA,
    error: RGBA,
    conflict: RGBA,
}

impl Colours {
    pub fn new() -> Self {
        let lookup = |name| colour_lookup_with_fallback(name, "foreground");
        Colours {
            unknown: lookup("meld:unknown-text"),
            new: lookup("meld:insert"),
            modified: lookup("meld:replace"),
            deleted: lookup("meld:delete"),
            error: lookup("meld:error"),
            conflict: lookup("meld:conflict"),
        }
    }

    pub fn text_style(&self, state: State) -> TextStyle {
        use pango::{Style::*, Weight};
        let (foreground, style, weight, strikethrough) = match state {
            State::Ignored | State::None => (Some(self.unknown), Normal, Weight::Normal, false),
            State::Normal => (None, Normal, Weight::Normal, false),
            State::NoChange | State::Spinner => (None, Italic, Weight::Normal, false),
            State::Error => (Some(self.error), Normal, Weight::Bold, false),
            State::Empty => (Some(self.unknown), Italic, Weight::Normal, false),
            State::New => (Some(self.new), Normal, Weight::Bold, false),
            State::Modified => (Some(self.modified), Normal, Weight::Bold, false),
            State::Renamed => (Some(self.modified), Normal, Weight::Normal, false),
            State::Conflict => (Some(self.conflict), Normal, Weight::Bold, false),
            State::Removed | State::Missing => (Some(self.deleted), Normal, Weight::Bold, true),
            State::NonExist => (Some(self.unknown), Normal, Weight::Normal, true),
        };
        TextStyle { foreground, style, weight, strikethrough }
    }

    /// The icon of a file (not of a folder) and its colour.
    fn file_icon(&self, state: State) -> (Option<&'static str>, Option<RGBA>) {
        const FILE: Option<&str> = Some("text-x-generic");
        match state {
            State::Error => (Some("dialog-warning-symbolic"), None),
            State::Empty => (None, None),
            State::New => (FILE, Some(self.new)),
            State::Modified | State::Renamed => (FILE, Some(self.modified)),
            State::Conflict => (FILE, Some(self.conflict)),
            State::Removed => (FILE, Some(self.deleted)),
            State::Missing | State::NonExist => (None, Some(self.unknown)),
            _ => (FILE, None),
        }
    }

    /// The icon of a row and its colour.
    pub fn icon(&self, pane: &Pane) -> (Option<&'static str>, Option<RGBA>) {
        let Some(state) = pane.state.filter(|_| pane.markup().is_some()) else {
            return (None, None);
        };
        let (name, tint) = match (pane.is_dir, state) {
            (true, State::Error | State::Empty) => (None, None),
            (true, _) => (Some("folder"), None),
            (false, _) => self.file_icon(state),
        };
        (pane.icon.or(name), tint)
    }
}

impl Default for Colours {
    fn default() -> Self {
        Self::new()
    }
}

mod imp {
    use super::*;
    use glib::subclass::Signal;
    use std::sync::OnceLock;

    #[derive(Default)]
    pub struct TreeRow {
        pub panes: RefCell<Box<[Pane]>>,
        /// Text for a further column
        pub remarks: RefCell<Box<str>>,
        /// Shared by all rows of a folder, since an object can have only a limited number of weak
        /// references.
        pub parent: RefCell<Option<Rc<glib::WeakRef<super::TreeRow>>>>,
        pub own_ref: OnceCell<Rc<glib::WeakRef<super::TreeRow>>>,
        pub children: OnceCell<gio::ListStore>,
        pub is_root: Cell<bool>,
        /// Whether the user sees the children, or would if the folders above were expanded
        pub is_expanded: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TreeRow {
        const NAME: &'static str = "MeldTreeRow";
        type Type = super::TreeRow;
    }

    impl ObjectImpl for TreeRow {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            // What the row shows is different, or whether there are rows in it.
            SIGNALS.get_or_init(|| vec![Signal::builder("changed").build()])
        }
    }
}

glib::wrapper! {
    /// A file or folder, or a message, in all panes.
    pub struct TreeRow(ObjectSubclass<imp::TreeRow>);
}

impl TreeRow {
    pub fn new(panes: Vec<Pane>) -> Self {
        let row: Self = glib::Object::new();
        row.imp().panes.replace(panes.into());
        row
    }

    /// A row for the given file in each pane.
    pub fn for_paths<P: AsRef<OsStr>>(paths: &[P]) -> Self {
        Self::new(paths.iter().map(|p| Pane::for_path(p.as_ref())).collect())
    }

    /// What the row shows in a pane.
    pub fn pane(&self, pane: usize) -> Pane {
        self.imp().panes.borrow().get(pane).cloned().unwrap_or_default()
    }

    /// Change what the row shows; `f` gets the panes.
    pub fn update<R>(&self, f: impl FnOnce(&mut [Pane]) -> R) -> R {
        let result = f(&mut self.imp().panes.borrow_mut());
        self.emit_changed();
        result
    }

    fn emit_changed(&self) {
        self.emit_by_name::<()>("changed", &[]);
    }

    pub fn connect_changed(&self, f: impl Fn(&Self) + 'static) -> glib::SignalHandlerId {
        self.connect_closure(
            "changed",
            false,
            glib::closure_local!(move |row: &Self| {
                f(row);
            }),
        )
    }

    pub fn state(&self, pane: usize) -> Option<State> {
        self.imp().panes.borrow().get(pane)?.state
    }

    /// Show the file in the way for its state.
    pub fn set_path_state(&self, pane: usize, state: State, is_dir: bool) {
        self.update(|panes| panes[pane].set_state(state, is_dir, None));
    }

    pub fn path(&self, pane: usize) -> Option<OsString> {
        self.imp().panes.borrow().get(pane)?.path.as_deref().map(OsStr::to_owned)
    }

    /// The file of each pane.
    pub fn paths(&self) -> Vec<Option<OsString>> {
        self.imp().panes.borrow().iter().map(|p| p.path.as_deref().map(OsStr::to_owned)).collect()
    }

    pub fn remarks(&self) -> String {
        self.imp().remarks.borrow().to_string()
    }

    pub fn set_remarks(&self, remarks: &str) {
        self.imp().remarks.replace(remarks.into());
        self.emit_changed();
    }

    /// Whether the row is for a folder, which may no longer exist.
    pub fn is_folder(&self, pane: usize) -> bool {
        let pane = self.pane(pane);
        let has_icon = pane.state.is_some_and(|s| !matches!(s, State::Error | State::Empty));
        (pane.is_dir && has_icon) || pane.path.is_some_and(|p| !p.is_empty() && isdir(&p))
    }

    // The tree

    /// The folder that the row is in.  None for the root, and for a row that has been removed.
    pub fn parent(&self) -> Option<TreeRow> {
        self.imp().parent.borrow().as_ref()?.upgrade()
    }

    pub fn is_root(&self) -> bool {
        self.imp().is_root.get()
    }

    /// Whether neither the row nor a folder above it has been removed.
    pub fn is_in_tree(&self) -> bool {
        std::iter::successors(Some(self.clone()), Self::parent).any(|row| row.is_root())
    }

    /// The list of the rows in this one.  Only created when it is needed.
    fn child_list(&self) -> &gio::ListStore {
        self.imp().children.get_or_init(gio::ListStore::new::<TreeRow>)
    }

    pub fn child_count(&self) -> u32 {
        self.imp().children.get().map_or(0, |children| children.n_items())
    }

    pub fn has_children(&self) -> bool {
        self.child_count() > 0
    }

    pub fn child(&self, position: u32) -> Option<TreeRow> {
        // Asked for a place far after its end, a list can answer the next question wrongly.
        let children = self.imp().children.get().filter(|list| position < list.n_items())?;
        children.item(position).and_downcast()
    }

    pub fn children(&self) -> impl Iterator<Item = TreeRow> + '_ {
        (0..self.child_count()).map_while(|i| self.child(i))
    }

    /// Insert rows that are not in a tree.  A single call for many rows is much faster.
    pub fn insert(&self, position: u32, rows: &[TreeRow]) {
        if rows.is_empty() {
            return;
        }
        let this = self.imp().own_ref.get_or_init(|| Rc::new(self.downgrade()));
        for row in rows {
            row.imp().parent.replace(Some(this.clone()));
        }
        let was_empty = !self.has_children();
        self.child_list().splice(position, 0, rows);
        if was_empty {
            self.emit_changed();
        }
    }

    /// Add rows at the end.
    pub fn append(&self, rows: &[TreeRow]) {
        self.insert(self.child_count(), rows);
    }

    /// Remove the row, but not if it is the root.
    pub fn remove(&self) {
        let Some(parent) = self.parent() else { return };
        self.imp().parent.replace(None);
        if let Some(position) = parent.child_list().find(self) {
            parent.child_list().remove(position);
        }
        if !parent.has_children() {
            parent.emit_changed();
        }
    }

    /// Remove all rows in this one.
    pub fn clear(&self) {
        if !self.has_children() {
            return;
        }
        for child in self.children() {
            child.imp().parent.replace(None);
        }
        self.child_list().remove_all();
        self.emit_changed();
    }

    /// The positions of the folders above and of this one, from the root on.  Rows can be compared
    /// by this: it is lower for those further up.
    pub fn place(&self) -> Vec<u32> {
        let mut place = Vec::new();
        let mut row = self.clone();
        while let Some(parent) = row.parent() {
            place.push(parent.child_list().find(&row).unwrap_or(0));
            row = parent;
        }
        place.push(0);
        place.reverse();
        place
    }
}

/// A walk through the rows, in the order in which a fully expanded tree shows them.
pub struct Walk {
    root: TreeRow,
    /// The folders above the row, each with a position in it
    folders: Vec<(TreeRow, u32)>,
}

impl Walk {
    /// Start at a row.
    pub fn new(row: &TreeRow) -> Self {
        let mut folders = Vec::new();
        let mut row = row.clone();
        while let Some(parent) = row.parent() {
            let position = parent.child_list().find(&row).unwrap_or(0);
            folders.push((parent.clone(), position));
            row = parent;
        }
        folders.reverse();
        Walk { root: row, folders }
    }

    fn row(&self) -> Option<TreeRow> {
        match self.folders.last() {
            Some((folder, position)) => folder.child(*position),
            None => Some(self.root.clone()),
        }
    }

    /// Go to the next row.
    pub fn down(&mut self) -> Option<TreeRow> {
        let row = self.row()?;
        if let Some(child) = row.child(0) {
            self.folders.push((row, 0));
            return Some(child);
        }
        while let Some((folder, position)) = self.folders.last_mut() {
            *position += 1;
            if let Some(row) = folder.child(*position) {
                return Some(row);
            }
            self.folders.pop();
        }
        None
    }

    /// Go to the previous row.
    pub fn up(&mut self) -> Option<TreeRow> {
        let (folder, position) = self.folders.last_mut()?;
        if *position == 0 {
            let folder = folder.clone();
            self.folders.pop();
            return Some(folder);
        }
        *position -= 1;
        let mut row = folder.child(*position)?;
        while let Some(last) = row.child_count().checked_sub(1) {
            let child = row.child(last)?;
            self.folders.push((row, last));
            row = child;
        }
        Some(row)
    }
}

/// The nearest rows before and after `row` for which `matches` is true.
pub fn previous_next(
    row: &TreeRow,
    matches: impl Fn(&TreeRow) -> bool,
) -> (Option<TreeRow>, Option<TreeRow>) {
    let (mut up, mut down) = (Walk::new(row), Walk::new(row));
    let previous = std::iter::from_fn(|| up.up()).find(&matches);
    let next = std::iter::from_fn(|| down.down()).find(&matches);
    (previous, next)
}

/// Whether a row is one of those between which the user can move with "next change".
pub fn is_change(row: &TreeRow) -> bool {
    // TODO of the original: matching on the first pane only is very poor
    !matches!(row.state(0), Some(State::Normal | State::NoChange | State::Empty))
}

/// A tree of files that are shown side by side in one or more panes.
#[derive(Clone)]
pub struct FileStore {
    roots: gio::ListStore,
    /// The rows that are not in a collapsed folder
    list: gtk::TreeListModel,
    panes: usize,
}

impl FileStore {
    pub fn new(panes: usize) -> Self {
        let roots = gio::ListStore::new::<TreeRow>();
        // Also rows for files have a list, since a list that is missing at first is never asked
        // for again.
        let list = gtk::TreeListModel::new(roots.clone(), false, false, |row| {
            Some(row.downcast_ref::<TreeRow>()?.child_list().clone().upcast())
        });
        FileStore { roots, list, panes }
    }

    pub fn panes(&self) -> usize {
        self.panes
    }

    pub fn list(&self) -> &gtk::TreeListModel {
        &self.list
    }

    pub fn root(&self) -> Option<TreeRow> {
        self.roots.item(0).and_downcast()
    }

    /// Start with a tree that has only a root.
    pub fn set_root(&self, root: &TreeRow) {
        if let Some(old) = self.root() {
            old.imp().is_root.set(false);
        }
        root.imp().is_root.set(true);
        self.roots.splice(0, self.roots.n_items(), std::slice::from_ref(root));
    }

    /// Remove all rows.
    pub fn clear(&self) {
        if let Some(root) = self.root() {
            root.imp().is_root.set(false);
        }
        self.roots.remove_all();
    }

    /// The row that is at a place now, or else the last one of the folder, or else the folder.
    pub fn nearest(&self, place: &[u32]) -> Option<TreeRow> {
        let mut row = self.root()?;
        let (&last, folders) = place.get(1..)?.split_last().unwrap_or((&0, &[]));
        if place.len() == 1 {
            return Some(row);
        }
        for &position in folders {
            let Some(folder) = row.child(position) else { return Some(row) };
            row = folder;
        }
        let count = row.child_count();
        Some(count.checked_sub(1).and_then(|end| row.child(last.min(end))).unwrap_or(row))
    }

    /// The rows that have one of the given states, from top to bottom.
    pub fn state_rows(&self, states: &[State]) -> Vec<TreeRow> {
        let Some(root) = self.root() else { return Vec::new() };
        // The original leaves out the root, which is not a change that could be opened.
        let mut walk = Walk::new(&root);
        std::iter::from_fn(|| walk.down())
            .filter(|row| row.state(0).is_some_and(|s| states.contains(&s)))
            .collect()
    }

    /// The visible row at a position.
    pub fn visible_row(&self, position: u32) -> Option<TreeRow> {
        row_of(&self.list.row(position)?)
    }

    pub fn visible_rows(&self) -> impl Iterator<Item = TreeRow> + '_ {
        (0..self.list.n_items()).map_while(|i| self.visible_row(i))
    }

    /// The entry of the list for a row.  None if it is in a collapsed folder, which `reveal`
    /// expands.
    fn list_row(&self, row: &TreeRow, reveal: bool) -> Option<gtk::TreeListRow> {
        if !row.is_in_tree() {
            return None;
        }
        let place = row.place();
        let mut entry = self.list.child_row(0)?;
        for &position in &place[1..] {
            if reveal {
                expand_entry(&entry);
            }
            entry = entry.child_row(position)?;
        }
        Some(entry)
    }

    /// The position of a row in the list, after expanding the folders above it.
    pub fn reveal(&self, row: &TreeRow) -> Option<u32> {
        Some(self.list_row(row, true)?.position())
    }

    /// The position of a row, if it is visible.
    pub fn position(&self, row: &TreeRow) -> Option<u32> {
        Some(self.list_row(row, false)?.position())
    }

    pub fn is_expanded(&self, row: &TreeRow) -> bool {
        self.list_row(row, false).is_some_and(|entry| entry.is_expanded())
    }

    /// Expand a folder and those above it.
    pub fn expand(&self, row: &TreeRow) {
        if let Some(entry) = self.list_row(row, true) {
            expand_entry(&entry);
        }
    }

    /// Expand a folder and all folders in it.
    pub fn expand_all(&self, row: &TreeRow) {
        let mut folders = vec![row.clone()];
        while let Some(folder) = folders.pop() {
            folder.imp().is_expanded.set(true);
            folders.extend(folder.children().filter(TreeRow::has_children));
        }
        // Folders that are expanded already are left out by `expand_entry`, but not all that is in
        // them is expanded.
        let mut entries: Vec<_> = self.list_row(row, true).into_iter().collect();
        while let Some(entry) = entries.pop() {
            entry.set_expanded(true);
            let children = (0..).map_while(|position| entry.child_row(position));
            entries.extend(children.filter(|e| row_of(e).is_some_and(|row| row.has_children())));
        }
    }

    pub fn collapse(&self, row: &TreeRow) {
        row.imp().is_expanded.set(false);
        if let Some(entry) = self.list_row(row, false) {
            entry.set_expanded(false);
        }
    }

    /// Collapse a folder and all folders in it.
    pub fn collapse_all(&self, row: &TreeRow) {
        let mut folders = vec![row.clone()];
        while let Some(folder) = folders.pop() {
            folder.imp().is_expanded.set(false);
            folders.extend(folder.children().filter(TreeRow::has_children));
        }
        self.collapse(row);
    }

    /// Expand a folder, or collapse it if it is expanded.
    pub fn toggle(&self, row: &TreeRow) {
        if self.is_expanded(row) {
            self.collapse(row);
        } else {
            self.expand(row);
        }
    }
}

/// The row of an entry of the list.
pub fn row_of(entry: &gtk::TreeListRow) -> Option<TreeRow> {
    entry.item().and_downcast()
}

/// Expand a folder, and the folders in it that were expanded before it was collapsed.
fn expand_entry(entry: &gtk::TreeListRow) {
    let Some(row) = row_of(entry) else { return };
    row.imp().is_expanded.set(true);
    if entry.is_expanded() {
        return;
    }
    entry.set_expanded(true);
    expand_children(entry, &row);
}

fn expand_children(entry: &gtk::TreeListRow, row: &TreeRow) {
    for (position, child) in (0..).zip(row.children()) {
        if child.imp().is_expanded.get() && child.has_children() {
            if let Some(entry) = entry.child_row(position) {
                expand_entry(&entry);
            }
        }
    }
}

/// The user has expanded or collapsed a folder in one of the views.
pub fn on_expanded(entry: &gtk::TreeListRow) {
    // GTK also tells this for the rows in a collapsed folder.  They are no longer in the list, and
    // only those in the list are expandable.
    let Some(row) = row_of(entry).filter(|_| entry.is_expandable()) else { return };
    let is_expanded = entry.is_expanded();
    if row.imp().is_expanded.replace(is_expanded) != is_expanded && is_expanded {
        expand_children(entry, &row);
    }
}

/// Python's `str.islower`.
#[doc(hidden)]
pub fn is_lower(text: &str) -> bool {
    let is_title = |c| {
        matches!(c, '\u{1c5}' | '\u{1c8}' | '\u{1cb}' | '\u{1f2}' | '\u{1f88}'..='\u{1f8f}'
            | '\u{1f98}'..='\u{1f9f}' | '\u{1fa8}'..='\u{1faf}' | '\u{1fbc}' | '\u{1fcc}'
            | '\u{1ffc}')
    };
    text.contains(char::is_lowercase) && !text.contains(|c: char| c.is_uppercase() || is_title(c))
}

/// Whether what the user searches for is in one of the names of a row.
///
/// With a slash the whole path is searched.  Capital letters matter only if there are some in
/// the key.
pub fn matches_search(row: &TreeRow, key: &str) -> bool {
    let ignore_case = is_lower(key);
    row.paths().into_iter().flatten().any(|path| {
        let text = if key.contains(std::path::is_separator) { path } else { basename(&path) };
        let text = text.to_string_lossy();
        if ignore_case {
            text.to_lowercase().contains(key)
        } else {
            text.contains(key)
        }
    })
}
