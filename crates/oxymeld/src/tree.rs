// SPDX-FileCopyrightText: 2002-2006 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2011-2015 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/tree.py` of Meld 3.24.1.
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
//! `meld/tree.py`.
//!
//! The original has a column for each property of a file, such as its icon and colours.  Here a
//! row is a single value with what is needed to find these properties when the row is drawn.
//! This takes much less memory in large trees.

use crate::style::colour_lookup_with_fallback;
use crate::treehelpers::{next_row, previous_next_paths};
use crate::ui::emblemcellrenderer::EmblemCellRenderer;
use gtk::gdk::{self, RGBA};
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{glib, pango, TreeIter, TreePath, TreeViewColumn};
use oxymeld_vc::ospath::{basename, isdir};
use std::cell::{OnceCell, RefCell};
use std::ffi::{OsStr, OsString};
use std::rc::Rc;

pub use oxymeld_vc::State;

/// The number of the first column that [`DiffTreeStore::new`] adds.
pub const FIRST_EXTRA_COLUMN: u32 = 1;
const ROW_COLUMN: i32 = 0;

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

    fn emblem(&self) -> Option<&'static str> {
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
}

/// The value of the first column.
#[derive(Clone, Debug, Default, glib::Boxed)]
#[boxed_type(name = "MeldTreeRow")]
struct Row(Rc<RefCell<Box<[Pane]>>>);

/// How the text for a state looks.
#[derive(Clone, Copy, Debug)]
struct TextStyle {
    foreground: Option<RGBA>,
    style: pango::Style,
    weight: pango::Weight,
    strikethrough: bool,
}

/// The colours, which are those at the time when the store is created.
struct Colours {
    unknown: RGBA,
    new: RGBA,
    modified: RGBA,
    deleted: RGBA,
    error: RGBA,
    conflict: RGBA,
}

impl Colours {
    fn new() -> Self {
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

    fn text_style(&self, state: State) -> TextStyle {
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
}

fn icon(pane: &Pane, colours: &Colours) -> (Option<&'static str>, Option<RGBA>) {
    let Some(state) = pane.state.filter(|_| pane.markup().is_some()) else { return (None, None) };
    let (name, tint) = match (pane.is_dir, state) {
        (true, State::Error | State::Empty) => (None, None),
        (true, _) => (Some("folder"), None),
        (false, _) => colours.file_icon(state),
    };
    (pane.icon.or(name), tint)
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct DiffTreeStore {
        pub(super) panes: OnceCell<usize>,
        pub(super) colours: OnceCell<Colours>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for DiffTreeStore {
        const NAME: &'static str = "MeldDiffTreeStore";
        type Type = super::DiffTreeStore;
        type ParentType = gtk::TreeStore;
    }

    impl ObjectImpl for DiffTreeStore {}
    crate::subclassable!(DiffTreeStore: gtk::TreeStore);
}

glib::wrapper! {
    /// A tree of files that are shown side by side in one or more panes.
    pub struct DiffTreeStore(ObjectSubclass<imp::DiffTreeStore>)
        @extends gtk::TreeStore,
        @implements gtk::TreeModel, gtk::Buildable;
}

impl DiffTreeStore {
    /// `extra_columns` are the types of further columns, starting at [`FIRST_EXTRA_COLUMN`].
    pub fn new(panes: usize, extra_columns: &[glib::Type]) -> Self {
        let store: Self = glib::Object::new();
        // These have just been created, so they are not set.
        let _ = store.imp().panes.set(panes);
        let _ = store.imp().colours.set(Colours::new());
        let mut types = vec![glib::translate::IntoGlib::into_glib(Row::static_type())];
        types.extend(extra_columns.iter().map(|t| glib::translate::IntoGlib::into_glib(*t)));
        // SAFETY: this is meant for subclasses that have no columns yet.
        unsafe {
            gtk::ffi::gtk_tree_store_set_column_types(
                store.as_ptr() as *mut gtk::ffi::GtkTreeStore,
                types.len() as i32,
                types.as_mut_ptr(),
            );
        }
        store
    }

    pub fn panes(&self) -> usize {
        self.imp().panes.get().copied().unwrap_or(0)
    }

    fn row(&self, row: &TreeIter) -> Row {
        self.value(row, ROW_COLUMN).get().unwrap_or_default()
    }

    /// What a row shows in a pane.
    pub fn pane(&self, row: &TreeIter, pane: usize) -> Pane {
        self.row(row).0.borrow().get(pane).cloned().unwrap_or_default()
    }

    /// Change what a row shows; `f` gets the panes.
    pub fn update<R>(&self, row: &TreeIter, f: impl FnOnce(&mut [Pane]) -> R) -> R {
        let result = f(&mut self.row(row).0.borrow_mut());
        if let Some(path) = self.path(row) {
            self.row_changed(&path, row);
        }
        result
    }

    /// Insert a row at a position; without one, at the end.
    pub fn insert_row(
        &self,
        parent: Option<&TreeIter>,
        position: Option<u32>,
        panes: Vec<Pane>,
    ) -> TreeIter {
        let row = Row(Rc::new(RefCell::new(panes.into())));
        self.insert_with_values(parent, position, &[(ROW_COLUMN as u32, &row)])
    }

    /// Add a row at the end for the given file in each pane.
    pub fn add_entries<P: AsRef<OsStr>>(&self, parent: Option<&TreeIter>, paths: &[P]) -> TreeIter {
        let panes = paths.iter().map(|p| Pane::for_path(p.as_ref())).collect();
        self.insert_row(parent, None, panes)
    }

    /// Add a row for a folder without entries.  `text` is markup.
    pub fn add_empty(&self, parent: Option<&TreeIter>, text: &str) -> TreeIter {
        self.insert_row(parent, None, self.empty_row(text))
    }

    pub fn empty_row(&self, text: &str) -> Vec<Pane> {
        let mut pane = Pane::default();
        pane.set_state(State::Empty, false, Some(text));
        vec![pane; self.panes()]
    }

    /// Add a row with an error message (plain text) in one of the panes.
    pub fn add_error(&self, parent: Option<&TreeIter>, message: &str, pane: usize) -> TreeIter {
        self.insert_row(parent, None, self.error_row(message, pane))
    }

    pub fn error_row(&self, message: &str, pane: usize) -> Vec<Pane> {
        let mut empty = Pane { state: Some(State::Error), ..Default::default() };
        empty.set_missing_details();
        let mut panes = vec![empty; self.panes()];
        if let Some(pane) = panes.get_mut(pane) {
            // The original does not escape it, so that texts with "&" or "<" are not shown.
            let text = glib::markup_escape_text(message);
            pane.set_state(State::Error, false, Some(&text));
        }
        panes
    }

    pub fn value_path(&self, row: &TreeIter, pane: usize) -> Option<OsString> {
        self.row(row).0.borrow().get(pane)?.path.as_deref().map(OsStr::to_owned)
    }

    /// The file of each pane.
    pub fn value_paths(&self, row: &TreeIter) -> Vec<Option<OsString>> {
        self.row(row).0.borrow().iter().map(|p| p.path.as_deref().map(OsStr::to_owned)).collect()
    }

    /// Whether a row is for a folder, which may no longer exist.
    pub fn is_folder(&self, row: &TreeIter, pane: usize) -> bool {
        let pane = self.pane(row, pane);
        let has_icon = pane.state.is_some_and(|s| !matches!(s, State::Error | State::Empty));
        (pane.is_dir && has_icon) || pane.path.is_some_and(|p| !p.is_empty() && isdir(&p))
    }

    /// Show the file of a row in the way for its state.
    pub fn set_path_state(&self, row: &TreeIter, pane: usize, state: State, is_dir: bool) {
        self.update(row, |panes| panes[pane].set_state(state, is_dir, None));
    }

    pub fn state(&self, row: &TreeIter, pane: usize) -> Option<State> {
        self.row(row).0.borrow().get(pane)?.state
    }

    /// The nearest changes before and after a row.
    pub fn find_previous_next_diff(&self, path: &TreePath) -> (Option<TreePath>, Option<TreePath>) {
        // TODO of the original: matching on the first pane only is very poor
        previous_next_paths(self, path, |row| {
            !matches!(self.state(row, 0), Some(State::Normal | State::NoChange | State::Empty))
        })
    }

    /// The rows that have one of the given states, from top to bottom.
    pub fn state_rows(&self, states: &[State]) -> Vec<TreeIter> {
        let rows = std::iter::successors(self.iter_first(), |row| next_row(self, row));
        // The original leaves out the root, which is not a change that could be opened.
        rows.skip(1).filter(|row| self.state(row, 0).is_some_and(|s| states.contains(&s))).collect()
    }
}

/// Calls `f` with the pane of a row that is to be drawn.
fn with_pane(model: &gtk::TreeModel, row: &TreeIter, pane: usize, f: impl FnOnce(&Pane, &Colours)) {
    let Some(store) = model.downcast_ref::<DiffTreeStore>() else { return };
    if let Some(colours) = store.imp().colours.get() {
        f(&store.pane(row, pane), colours);
    }
}

/// Let a column of a view of a [`DiffTreeStore`] show a property of the files of a pane.
pub fn set_cell_data(
    column: &TreeViewColumn,
    cell: &impl IsA<gtk::CellRenderer>,
    pane: usize,
    f: impl Fn(&gtk::CellRenderer, &Pane) + 'static,
) {
    let set = move |_: &TreeViewColumn, cell: &gtk::CellRenderer, model: &_, row: &TreeIter| {
        with_pane(model, row, pane, |pane, _| f(cell, pane));
    };
    TreeViewColumnExt::set_cell_data_func(column, cell, Some(Box::new(set)));
}

/// Let a column of a view of a [`DiffTreeStore`] show icon and name of the files of a pane.
pub fn set_name_cell_data(
    column: &TreeViewColumn,
    icon_cell: &EmblemCellRenderer,
    text_cell: &gtk::CellRendererText,
    pane: usize,
) {
    let set_icon = move |_: &TreeViewColumn, cell: &gtk::CellRenderer, model: &_, row: &_| {
        with_pane(model, row, pane, |pane, colours| {
            let (name, tint) = icon(pane, colours);
            cell.set_property("icon-name", name);
            cell.set_property("emblem-name", pane.emblem());
            cell.set_property("icon-tint", tint);
        });
    };
    let set_text = move |_: &TreeViewColumn, cell: &gtk::CellRenderer, model: &_, row: &_| {
        with_pane(model, row, pane, |pane, colours| {
            let markup = pane.markup();
            let style = pane.state.filter(|_| markup.is_some()).map(|s| colours.text_style(s));
            cell.set_property("markup", markup);
            cell.set_property("foreground-rgba", style.and_then(|s| s.foreground));
            cell.set_property("style", style.map_or(pango::Style::Normal, |s| s.style));
            let weight = style.map_or(0, |s| glib::translate::IntoGlib::into_glib(s.weight));
            cell.set_property("weight", weight);
            cell.set_property("strikethrough", style.is_some_and(|s| s.strikethrough));
        });
    };
    TreeViewColumnExt::set_cell_data_func(column, icon_cell, Some(Box::new(set_icon)));
    TreeViewColumnExt::set_cell_data_func(column, text_cell, Some(Box::new(set_text)));
}

/// Set the model of a view, and make it searchable.
pub fn set_model(view: &gtk::TreeView, model: &DiffTreeStore) {
    view.set_model(Some(model));
    // GTK does not search if there is no column that it could convert to a text.
    view.set_search_column(ROW_COLUMN);
    view.set_search_equal_func(|model, _, key, row| !matches_search(model, key, row));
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
fn matches_search(model: &gtk::TreeModel, key: &str, row: &TreeIter) -> bool {
    let Some(store) = model.downcast_ref::<DiffTreeStore>() else { return false };
    let ignore_case = is_lower(key);
    store.value_paths(row).into_iter().flatten().any(|path| {
        let text = if key.contains('/') { path } else { basename(&path) };
        let text = text.to_string_lossy();
        if ignore_case {
            text.to_lowercase().contains(key)
        } else {
            text.contains(key)
        }
    })
}

/// Show the context menu at the cursor, for the signal `popup-menu`.
pub fn on_popup_menu(view: &gtk::TreeView, menu: &gtk::Menu) -> bool {
    let (path, _) = TreeViewExt::cursor(view);
    let window = view.bin_window();
    let (Some(path), Some(window)) = (path, window) else {
        menu.popup_at_pointer(None);
        return true;
    };
    // Always to the right of the first column, whichever column the cursor is in
    let area = view.background_area(Some(&path), view.column(0).as_ref());
    let (corner, own_corner) = (gdk::Gravity::SouthEast, gdk::Gravity::NorthWest);
    menu.popup_at_rect(&window, &area, corner, own_corner, None);
    true
}

/// Select the clicked row and show the context menu, for the signal `button-press-event`.
///
/// Nothing remains selected in the `views` beside this one.
pub fn on_button_press(
    view: &gtk::TreeView,
    views: &[gtk::TreeView],
    menu: &gtk::Menu,
    event: &gdk::Event,
) -> bool {
    for other in views.iter().filter(|v| *v != view) {
        other.selection().unselect_all();
    }
    if !event.triggers_context_menu() || event.event_type() != gdk::EventType::ButtonPress {
        return false;
    }
    view.grab_focus();
    let Some((x, y)) = event.coords() else { return false };
    let Some((Some(path), ..)) = view.path_at_pos(x as i32, y as i32) else { return false };
    let selection = view.selection();
    if !selection.path_is_selected(&path) {
        selection.unselect_all();
        selection.select_path(&path);
        TreeViewExt::set_cursor(view, &path, None::<&TreeViewColumn>, false);
    }
    menu.popup_at_pointer(Some(event));
    true
}

/// Remove the bindings for scrolling sideways, as these keys switch between tabs.
pub fn remove_scroll_bindings() {
    use gdk::keys::constants as key;
    for class in [c"GtkScrolledWindow", c"GtkTreeView"] {
        for key in [key::Page_Up, key::KP_Page_Up, key::Page_Down, key::KP_Page_Down] {
            // SAFETY: a static name; a null pointer means that there is no such set.
            unsafe {
                let set = gtk::ffi::gtk_binding_set_find(class.as_ptr());
                if !set.is_null() {
                    let control = gdk::ffi::GDK_CONTROL_MASK;
                    gtk::ffi::gtk_binding_entry_remove(set, *key, control);
                }
            }
        }
    }
}
