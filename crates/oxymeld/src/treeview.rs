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

//! A view of the files in one pane, for the folder comparison and the version control view.

use crate::melddoc::MeldDoc;
use crate::misc::guard;
use crate::settings::meld_settings;
use crate::tree::{
    is_change, matches_search, on_expanded, previous_next, row_of, Colours, FileStore, Pane,
    TreeRow,
};
use crate::ui::fileicon::FileIcon;
use crate::ui::gtkutil::popup_menu;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, gio, glib, graphene};
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;

/// Shows a row in the widget of a cell.
type Show = Rc<dyn Fn(&gtk::Widget, &TreeRow)>;

mod imp {
    use super::*;

    /// What a cell shows at the moment
    struct Shown {
        entry: gtk::TreeListRow,
        row: TreeRow,
        entry_handler: glib::SignalHandlerId,
        row_handler: glib::SignalHandlerId,
    }

    #[derive(Default)]
    pub struct TreeCell {
        shown: RefCell<Option<Shown>>,
        pub show: OnceCell<Show>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TreeCell {
        const NAME: &'static str = "MeldTreeCell";
        type Type = super::TreeCell;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("tree-cell");
            class.set_layout_manager_type::<gtk::BinLayout>();
        }
    }

    impl ObjectImpl for TreeCell {
        fn dispose(&self) {
            self.set_entry(None);
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for TreeCell {}

    impl TreeCell {
        pub fn row(&self) -> Option<TreeRow> {
            self.shown.borrow().as_ref().map(|shown| shown.row.clone())
        }

        pub fn set_entry(&self, entry: Option<gtk::TreeListRow>) {
            if let Some(old) = self.shown.take() {
                old.entry.disconnect(old.entry_handler);
                old.row.disconnect(old.row_handler);
            }
            let child = self.obj().first_child();
            if let Some(expander) = child.and_downcast_ref::<gtk::TreeExpander>() {
                expander.set_list_row(entry.as_ref());
            }
            let Some(entry) = entry else { return };
            let Some(row) = row_of(&entry) else { return };
            let weak = self.obj().downgrade();
            let row_handler = row.connect_changed(move |_| {
                if let Some(cell) = weak.upgrade() {
                    cell.imp().update();
                }
            });
            let entry_handler = entry.connect_expanded_notify(|entry| {
                guard(|| on_expanded(entry));
            });
            self.shown.replace(Some(Shown { entry, row, entry_handler, row_handler }));
            self.update();
        }

        fn update(&self) {
            let (Some(row), Some(child)) = (self.row(), self.obj().first_child()) else { return };
            let content = match child.downcast_ref::<gtk::TreeExpander>() {
                Some(expander) => {
                    expander.set_hide_expander(!row.has_children());
                    expander.child()
                }
                None => Some(child),
            };
            if let (Some(show), Some(content)) = (self.show.get(), content) {
                guard(|| show(&content, &row));
            }
        }
    }
}

glib::wrapper! {
    /// A cell of a view, which knows its row.
    pub struct TreeCell(ObjectSubclass<imp::TreeCell>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

/// The nearest widget inside of `widget`, or this one, that shows a row.
fn row_in(widget: &gtk::Widget) -> Option<TreeRow> {
    if let Some(cell) = widget.downcast_ref::<TreeCell>() {
        return cell.imp().row();
    }
    let children = std::iter::successors(widget.first_child(), |child| child.next_sibling());
    children.into_iter().find_map(|child| row_in(&child))
}

/// Create a column.  `create` makes the content of a cell, and `show` lets it show a row.
fn column<W: IsA<gtk::Widget>>(
    title: &str,
    create: impl Fn() -> W + 'static,
    show: impl Fn(&W, &TreeRow) + 'static,
) -> gtk::ColumnViewColumn {
    let show: Show = Rc::new(move |widget, row| {
        // Also for the content of an expander, which `create` makes
        if let Some(widget) = widget.downcast_ref::<W>() {
            show(widget, row);
        }
    });
    let is_name = W::static_type() == NameCell::static_type();
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
        let cell: TreeCell = glib::Object::new();
        // The cell has just been created.
        let _ = cell.imp().show.set(show.clone());
        let content = create();
        if is_name {
            let expander = gtk::TreeExpander::builder().child(&content).focusable(false).build();
            expander.set_parent(&cell);
        } else {
            content.set_parent(&cell);
        }
        // The keys move between rows, not cells.
        item.set_focusable(false);
        item.set_child(Some(&cell));
    });
    let set_entry = |item: &glib::Object, is_bound: bool| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
        if let Some(cell) = item.child().and_downcast::<TreeCell>() {
            cell.imp().set_entry(item.item().and_downcast().filter(|_| is_bound));
        }
    };
    factory.connect_bind(move |_, item| set_entry(item, true));
    factory.connect_unbind(move |_, item| set_entry(item, false));
    gtk::ColumnViewColumn::builder().title(title).factory(&factory).resizable(true).build()
}

/// A column with a text.
pub fn text_column(
    title: &str,
    xalign: f32,
    show: impl Fn(&gtk::Label, &TreeRow) + 'static,
) -> gtk::ColumnViewColumn {
    let create = move || gtk::Label::builder().xalign(xalign).single_line_mode(true).build();
    column(title, create, show)
}

mod name_imp {
    use super::*;

    #[derive(Default)]
    pub struct NameCell {
        pub icon: FileIcon,
        pub label: gtk::Label,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for NameCell {
        const NAME: &'static str = "MeldNameCell";
        type Type = super::NameCell;
        type ParentType = gtk::Box;
    }

    impl ObjectImpl for NameCell {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.set_spacing(4);
            self.label.set_xalign(0.0);
            self.label.set_single_line_mode(true);
            obj.append(&self.icon);
            obj.append(&self.label);
        }
    }

    impl WidgetImpl for NameCell {}
    impl BoxImpl for NameCell {}
}

glib::wrapper! {
    /// Icon and name of a file.
    pub struct NameCell(ObjectSubclass<name_imp::NameCell>)
        @extends gtk::Box, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Orientable;
}

impl NameCell {
    fn show(&self, pane: &Pane, colours: &Colours) {
        let imp = self.imp();
        let (icon, tint) = colours.icon(pane);
        imp.icon.set(icon, tint, pane.emblem());
        let markup = pane.markup().unwrap_or_default();
        imp.label.set_markup(&match pane.state {
            Some(state) => colours.text_style(state).apply(&markup),
            None => markup,
        });
    }
}

type Handler = Box<dyn Fn()>;

struct Inner {
    view: gtk::ColumnView,
    window: gtk::ScrolledWindow,
    colours: RefCell<Colours>,
    store: RefCell<Option<FileStore>>,
    selection: RefCell<Option<gtk::MultiSelection>>,
    /// The row that had the focus last
    cursor: RefCell<Option<TreeRow>>,
    on_selected: OnceCell<Handler>,
    on_focus: OnceCell<Handler>,
    was_focused: Cell<bool>,
    /// Set when rows have been hidden or removed, until this is handled.  With the folder that
    /// gets the cursor.
    hidden: RefCell<Option<Option<TreeRow>>>,
    focus_handler: RefCell<Option<(glib::WeakRef<gtk::Window>, glib::SignalHandlerId)>>,
    settings_handler: RefCell<Option<glib::SignalHandlerId>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(handler) = self.settings_handler.take() {
            meld_settings().disconnect(handler);
        }
    }
}

/// The view of a pane, with scrollbars.
#[derive(Clone)]
pub struct FileTree(Rc<Inner>);

impl FileTree {
    /// A view with the column for the names.  `pane` is the one whose files are shown.
    pub fn new(name_title: &str, pane: usize) -> Self {
        let view = gtk::ColumnView::builder()
            .css_classes(["file-tree"])
            .tab_behavior(gtk::ListTabBehavior::Item)
            .build();
        let window =
            gtk::ScrolledWindow::builder().child(&view).hexpand(true).vexpand(true).build();
        let tree = FileTree(Rc::new(Inner {
            view: view.clone(),
            window,
            colours: RefCell::default(),
            store: RefCell::default(),
            selection: RefCell::default(),
            cursor: RefCell::default(),
            on_selected: OnceCell::default(),
            on_focus: OnceCell::default(),
            was_focused: Cell::default(),
            hidden: RefCell::default(),
            focus_handler: RefCell::default(),
            settings_handler: RefCell::default(),
        }));

        let weak = Rc::downgrade(&tree.0);
        let names = column::<NameCell>(name_title, glib::Object::new, move |cell, row| {
            if let Some(tree) = weak.upgrade() {
                cell.show(&row.pane(pane), &tree.colours.borrow());
            }
        });
        names.set_expand(true);
        view.append_column(&names);

        let weak = Rc::downgrade(&tree.0);
        let handler = meld_settings().connect_changed(move |_, key| {
            if let Some(tree) = weak.upgrade().filter(|_| key == "style-scheme") {
                tree.colours.replace(Colours::new());
                // Shows all rows again.
                tree.view.set_model(None::<&gtk::MultiSelection>);
                tree.view.set_model(tree.selection.borrow().as_ref());
            }
        });
        tree.0.settings_handler.replace(Some(handler));

        let weak = Rc::downgrade(&tree.0);
        view.connect_root_notify(move |_| {
            if let Some(tree) = weak.upgrade() {
                FileTree(tree).follow_focus();
            }
        });
        tree
    }

    /// Notice when the focus comes to the view, or to another row in it.
    ///
    /// GtkEventControllerFocus does not always tell this: when the focus goes from one view to
    /// another, both can be left with the state of a view with the focus.
    fn follow_focus(&self) {
        if let Some((window, handler)) = self.0.focus_handler.take() {
            if let Some(window) = window.upgrade() {
                window.disconnect(handler);
            }
        }
        let Some(window) = self.0.view.root().and_downcast::<gtk::Window>() else { return };
        let weak = Rc::downgrade(&self.0);
        let handler = window.connect_focus_widget_notify(move |_| {
            let Some(tree) = weak.upgrade().map(FileTree) else { return };
            let is_focused = tree.is_focused();
            let was_focused = tree.0.was_focused.replace(is_focused);
            if is_focused && !was_focused {
                if let Some(handler) = tree.0.on_focus.get() {
                    guard(handler);
                }
            } else if is_focused {
                // The cursor can be moved without a change of the selection.
                notify(&weak);
            }
        });
        self.0.focus_handler.replace(Some((window.downgrade(), handler)));
    }

    /// Call a function when the view gets the focus.
    pub fn connect_focus(&self, f: impl Fn() + 'static) {
        // Only the first one counts.
        let _ = self.0.on_focus.set(Box::new(f));
    }

    pub fn view(&self) -> &gtk::ColumnView {
        &self.0.view
    }

    /// The widget to put into the window
    pub fn window(&self) -> &gtk::ScrolledWindow {
        &self.0.window
    }

    /// Show or hide the titles of the columns.
    pub fn set_header_visible(&self, visible: bool) {
        // There is no function for this.  The first child has been the header since GTK 4.0.
        let header = self.0.view.first_child();
        if let Some(header) = header.filter(|widget| widget.css_name() == "header") {
            header.set_visible(visible);
        }
    }

    pub fn set_store(&self, store: Option<&FileStore>) {
        let selection = store.map(|store| {
            let selection = gtk::MultiSelection::new(Some(store.list().clone()));
            let weak = Rc::downgrade(&self.0);
            selection.connect_selection_changed(move |_, _, _| notify(&weak));
            let weak = Rc::downgrade(&self.0);
            selection.connect_items_changed(move |_, _, removed, _| {
                let Some(tree) = weak.upgrade().filter(|_| removed > 0).map(FileTree) else {
                    return;
                };
                // The first change tells whether the row with the cursor has been hidden.
                let is_waiting = tree.0.hidden.borrow().is_some();
                let folder = tree.collapsed_folder();
                if folder.is_some() || !is_waiting {
                    tree.0.hidden.replace(Some(folder));
                }
                if !is_waiting {
                    // Not now, as the view itself has still to handle the change
                    let weak = weak.clone();
                    glib::idle_add_local_once(move || {
                        if let Some(tree) = weak.upgrade().map(FileTree) {
                            tree.rows_hidden();
                        }
                    });
                }
            });
            selection
        });
        self.0.view.set_model(selection.as_ref());
        self.0.selection.replace(selection);
        self.0.store.replace(store.cloned());
        self.0.cursor.replace(None);
    }

    fn store(&self) -> Option<FileStore> {
        self.0.store.borrow().clone()
    }

    /// Call a function when the user selects something or moves the cursor.
    pub fn connect_selected(&self, f: impl Fn() + 'static) {
        // Only the first one counts.
        let _ = self.0.on_selected.set(Box::new(f));
    }

    pub fn connect_activated(&self, f: impl Fn(&TreeRow) + 'static) {
        let weak = Rc::downgrade(&self.0);
        self.0.view.connect_activate(move |_, position| {
            let store = weak.upgrade().and_then(|tree| tree.store.borrow().clone());
            if let Some(row) = store.and_then(|store| store.visible_row(position)) {
                guard(|| f(&row));
            }
        });
    }

    /// Do what a double click on a row does.
    #[doc(hidden)]
    pub fn activate(&self, row: &TreeRow) {
        if let Some(position) = self.store().and_then(|store| store.position(row)) {
            self.0.view.emit_by_name::<()>("activate", &[&position]);
        }
    }

    /// Call a function when the user presses a key, before GTK handles it.
    pub fn connect_key(
        &self,
        f: impl Fn(gdk::Key, gdk::ModifierType) -> glib::Propagation + 'static,
    ) {
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(move |_, key, _, state| {
            let modifiers = state & gtk::accelerator_get_default_mod_mask();
            guard(|| f(key, modifiers)).unwrap_or(glib::Propagation::Proceed)
        });
        self.0.view.add_controller(keys);
    }

    /// Show a context menu for the selected rows.  `clicked` is called for each click before.
    pub fn set_menu(&self, menu: &gio::Menu, clicked: impl Fn() + 'static) {
        let click = gtk::GestureClick::new();
        click.set_button(0);
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let (weak, model) = (Rc::downgrade(&self.0), menu.clone());
        click.connect_pressed(move |gesture, _, x, y| {
            clicked();
            let Some(tree) = weak.upgrade().map(FileTree) else { return };
            let event = gesture.current_event();
            if !event.is_some_and(|event| event.triggers_context_menu()) {
                return;
            }
            gesture.set_state(gtk::EventSequenceState::Claimed);
            tree.view().grab_focus();
            let Some(row) = tree.row_at(x, y) else { return };
            if !tree.selected().contains(&row) {
                tree.set_cursor(&row);
            }
            show_menu(tree.view(), &model, (x, y));
        });
        self.0.view.add_controller(click);

        let (weak, model) = (Rc::downgrade(&self.0), menu.clone());
        self.connect_key(move |key, modifiers| {
            let is_menu_key = key == gdk::Key::Menu
                || (key == gdk::Key::F10 && modifiers == gdk::ModifierType::SHIFT_MASK);
            let Some(tree) = weak.upgrade().filter(|_| is_menu_key) else {
                return glib::Propagation::Proceed;
            };
            let focused = tree.view.root().and_then(|root| root.focus());
            let area = focused.and_then(|widget| widget.compute_bounds(&tree.view));
            let place = area.map_or((0.0, 0.0), |a| (a.x() + 30.0, a.y() + a.height()));
            show_menu(&tree.view, &model, (place.0.into(), place.1.into()));
            glib::Propagation::Stop
        });
    }

    /// The row at a place in the view.
    fn row_at(&self, x: f64, y: f64) -> Option<TreeRow> {
        let view: &gtk::Widget = self.0.view.upcast_ref();
        let picked = view.pick(x, y, gtk::PickFlags::DEFAULT)?;
        let above = std::iter::successors(Some(picked), |widget| widget.parent());
        let row = above.take_while(|widget| widget != view).find(|w| w.css_name() == "row")?;
        row_in(&row)
    }

    /// Whether the view has the focus.
    pub fn is_focused(&self) -> bool {
        let focus = self.0.view.root().and_then(|root| root.focus());
        // While the list is empty, the focus can only be on the window around it.
        focus.is_some_and(|w| w == self.0.window || w.is_ancestor(&self.0.window))
    }

    /// The row on which the user is.
    pub fn cursor(&self) -> Option<TreeRow> {
        let focused = self.0.view.root().and_then(|root| root.focus());
        let focused = focused.filter(|widget| widget.is_ancestor(&self.0.view));
        let row = focused.filter(|widget| widget.css_name() == "row").and_then(|w| row_in(&w));
        if row.is_some() {
            self.0.cursor.replace(row);
        }
        let known = self.0.cursor.borrow().clone();
        known.filter(TreeRow::is_in_tree).or_else(|| self.selected().into_iter().next())
    }

    /// Select a row, and nothing else, and scroll to it.  Expands the folders above it.
    pub fn set_cursor(&self, row: &TreeRow) {
        self.scroll_to(row, gtk::ListScrollFlags::FOCUS | gtk::ListScrollFlags::SELECT);
    }

    /// Give a row the cursor, but do not select it.
    pub fn move_focus(&self, row: &TreeRow) {
        self.scroll_to(row, gtk::ListScrollFlags::FOCUS);
    }

    fn scroll_to(&self, row: &TreeRow, flags: gtk::ListScrollFlags) {
        let Some(position) = self.store().and_then(|store| store.reveal(row)) else { return };
        self.0.cursor.replace(Some(row.clone()));
        // The folder that has just been collapsed does not get the cursor any more.
        if let Some(folder) = self.0.hidden.borrow_mut().as_mut() {
            *folder = None;
        }
        self.0.view.scroll_to(position, None, flags, None);
    }

    /// The folder with the cursor, if the user has just collapsed it.
    fn collapsed_folder(&self) -> Option<TreeRow> {
        let (store, row) = (self.store()?, self.0.cursor.borrow().clone()?);
        if !self.0.was_focused.get() || !row.is_in_tree() || store.position(&row).is_some() {
            return None;
        }
        let mut folders = std::iter::successors(row.parent(), TreeRow::parent);
        folders.find(|folder| store.position(folder).is_some())
    }

    /// Give a row the cursor and the focus, but do not select it.
    ///
    /// When the row with the focus is removed, GTK gives the focus to any other widget.
    pub fn focus_on(&self, row: &TreeRow) {
        self.move_focus(row);
        self.0.view.grab_focus();
    }

    /// Rows have been hidden or removed.
    fn rows_hidden(&self) {
        if let Some(folder) = self.0.hidden.take().flatten().filter(TreeRow::is_in_tree) {
            self.set_cursor(&folder);
            self.take_focus();
        }
        // GTK does not tell when selected rows are no longer in the list.
        notify(&Rc::downgrade(&self.0));
    }

    /// Take the focus if no other widget has it.
    ///
    /// GTK gives it to the scrolled window as long as the list is empty, and to nothing when the
    /// row that had it is removed.
    pub fn take_focus(&self) {
        let Some(root) = self.0.view.root().filter(|_| self.0.view.is_mapped()) else { return };
        if root.focus().is_none_or(|w| w.is::<gtk::ScrolledWindow>()) {
            self.0.view.grab_focus();
        }
    }

    /// The selected rows, from top to bottom.
    pub fn selected(&self) -> Vec<TreeRow> {
        let (Some(store), Some(selection)) = (self.store(), self.selection()) else {
            return Vec::new();
        };
        let positions = selection.selection();
        let positions = (0..positions.size()).map(|i| positions.nth(i as u32));
        positions.filter_map(|position| store.visible_row(position)).collect()
    }

    fn selection(&self) -> Option<gtk::MultiSelection> {
        self.0.selection.borrow().clone()
    }

    pub fn unselect_all(&self) {
        if let Some(selection) = self.selection() {
            selection.unselect_all();
        }
    }

    /// Select these rows, and nothing else.  The first one gets the cursor.
    pub fn select(&self, rows: &[TreeRow]) {
        self.unselect_all();
        let (Some(first), Some(store)) = (rows.first(), self.store()) else { return };
        self.set_cursor(first);
        for row in &rows[1..] {
            if let (Some(position), Some(selection)) = (store.position(row), self.selection()) {
                selection.select_item(position, false);
            }
        }
    }

    /// Go to the next row (or the previous one, if `step` is -1) with a text in one of its names.
    /// If `step` is 0, that can be the current one.  Returns whether there is one.
    pub fn search(&self, key: &str, step: i32) -> bool {
        let Some(store) = self.store() else { return false };
        let count = i64::from(store.list().n_items());
        let current = self.cursor().and_then(|row| store.position(&row)).map_or(0, i64::from);
        let direction = if step < 0 { -1 } else { 1 };
        let start = current + i64::from(step);
        let positions = (0..count).map(|i| (start + i * direction).rem_euclid(count));
        let mut rows = positions.filter_map(|position| store.visible_row(position as u32));
        let found = rows.find(|row| matches_search(row, key));
        if let Some(row) = &found {
            self.set_cursor(row);
        }
        found.is_some()
    }
}

/// Show a menu at a place in a view.
fn show_menu(view: &gtk::ColumnView, model: &gio::Menu, (x, y): (f64, f64)) {
    // As a child of the view it would not get the height that it needs.
    let Some(doc) = view.ancestor(MeldDoc::static_type()) else { return };
    let place = view.compute_point(&doc, &graphene::Point::new(x as f32, y as f32));
    if let Some(place) = place {
        popup_menu(&doc, model, (place.x().into(), place.y().into()));
    }
}

fn notify(tree: &std::rc::Weak<Inner>) {
    let Some(tree) = tree.upgrade() else { return };
    if let Some(f) = tree.on_selected.get() {
        guard(f);
    }
}

/// The changes around the cursor
#[derive(Default)]
pub struct NearChanges {
    current: RefCell<Option<TreeRow>>,
    pub previous: RefCell<Option<TreeRow>>,
    pub next: RefCell<Option<TreeRow>>,
}

impl NearChanges {
    pub fn clear(&self) {
        self.current.take();
        self.previous.take();
        self.next.take();
    }

    /// The row on which the cursor was at the last update
    pub fn current(&self) -> Option<TreeRow> {
        self.current.borrow().clone()
    }

    /// The cursor is on this row now; if `always`, the tree may have changed.
    pub fn update(&self, cursor: Option<TreeRow>, always: bool) {
        let Some(cursor) = cursor else {
            self.clear();
            return;
        };
        let old = self.current.replace(Some(cursor.clone()));
        if !always && old.as_ref() == Some(&cursor) {
            return;
        }
        // Nothing changes if the cursor stays between two changes, and was not on one.
        let was_on_change = old.is_none_or(|row| is_change(&row));
        let is_between = || {
            let place = cursor.place();
            let previous = self.previous.borrow().as_ref().map(TreeRow::place);
            let next = self.next.borrow().as_ref().map(TreeRow::place);
            previous.is_none_or(|p| p < place) && next.is_none_or(|n| place < n)
        };
        if always || was_on_change || !is_between() {
            let (previous, next) = previous_next(&cursor, is_change);
            self.previous.replace(previous);
            self.next.replace(next);
        }
    }
}

/// A bar for searching in the names of the files.  It appears when the user starts to type.
#[derive(Clone)]
pub struct TreeSearch {
    pub bar: gtk::SearchBar,
    entry: gtk::SearchEntry,
}

impl TreeSearch {
    /// `current` gives the view in which to search.
    pub fn new(current: impl Fn() -> Option<FileTree> + 'static) -> Self {
        let entry = gtk::SearchEntry::builder().width_chars(30).build();
        let bar = gtk::SearchBar::builder().child(&entry).css_classes(["tree-search"]).build();
        bar.connect_entry(&entry);
        let current = Rc::new(current);
        let search = {
            let current = current.clone();
            Rc::new(move |entry: &gtk::SearchEntry, step| {
                let (text, tree) = (entry.text(), current());
                let Some(tree) = tree.filter(|_| !text.is_empty()) else {
                    entry.remove_css_class("error");
                    return;
                };
                if tree.search(&text, step) {
                    entry.remove_css_class("error");
                } else {
                    entry.add_css_class("error");
                }
            })
        };
        let changed = search.clone();
        entry.connect_search_changed(move |entry| changed(entry, 0));
        let next = search.clone();
        entry.connect_next_match(move |entry| next(entry, 1));
        let previous = search.clone();
        entry.connect_previous_match(move |entry| previous(entry, -1));
        let close = {
            let bar = bar.downgrade();
            move || {
                let Some(bar) = bar.upgrade() else { return };
                bar.set_search_mode(false);
                if let Some(tree) = current() {
                    tree.view().grab_focus();
                }
            }
        };
        let done = close.clone();
        entry.connect_activate(move |_| done());

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let target = entry.downgrade();
        keys.connect_key_pressed(move |_, key, _, _| {
            let Some(entry) = target.upgrade() else { return glib::Propagation::Proceed };
            match key {
                gdk::Key::Down => search(&entry, 1),
                gdk::Key::Up => search(&entry, -1),
                gdk::Key::Escape => close(),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        entry.add_controller(keys);
        TreeSearch { bar, entry }
    }

    /// Open the bar when the user types in this widget.
    pub fn capture(&self, widget: &impl IsA<gtk::Widget>) {
        self.bar.set_key_capture_widget(Some(widget));
    }

    pub fn open(&self) {
        self.bar.set_search_mode(true);
        self.entry.grab_focus();
    }
}
