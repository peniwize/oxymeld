// SPDX-FileCopyrightText: 2002-2009 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2010-2011, 2013, 2018 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/ui/listwidget.py` of Meld 3.24.1.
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

//! Simple lists that the user can edit; a port of `meld/ui/listwidget.py`.

use gtk::prelude::*;

/// The parts of the widget that [`EditableList`] needs.
pub struct ListParts {
    pub treeview: gtk::TreeView,
    pub remove: gtk::ToolButton,
    pub move_up: gtk::ToolButton,
    pub move_down: gtk::ToolButton,
}

/// Adding, removing and moving of items, and the sensitivity of the buttons for that.
pub trait EditableList: IsA<gtk::Widget> {
    fn parts(&self) -> ListParts;

    fn model(&self) -> Option<gtk::ListStore> {
        self.parts().treeview.model().and_downcast()
    }

    /// The selected item and its position.
    fn selected(&self) -> Option<(gtk::ListStore, gtk::TreeIter, i32)> {
        let (model, iter) = self.parts().treeview.selection().selected()?;
        let position = *model.path(&iter)?.indices().first()?;
        Some((model.downcast().ok()?, iter, position))
    }

    fn setup_sensitivity_handling(&self) {
        let update = || {
            let weak = self.downgrade();
            move || {
                if let Some(list) = weak.upgrade() {
                    list.update_sensitivity();
                }
            }
        };
        if let Some(model) = self.model() {
            let changed = update();
            model.connect_row_inserted(move |_, _, _| changed());
            let changed = update();
            model.connect_local("rows-reordered", false, move |_| {
                changed();
                None
            });
        }
        let changed = update();
        self.parts().treeview.selection().connect_changed(move |_| changed());
        self.update_sensitivity();
    }

    fn update_sensitivity(&self) {
        let parts = self.parts();
        let selected = self.selected();
        parts.remove.set_sensitive(selected.is_some());
        let position = selected.map(|(model, _, i)| (i, model.iter_n_children(None)));
        parts.move_up.set_sensitive(position.is_some_and(|(i, _)| i > 0));
        parts.move_down.set_sensitive(position.is_some_and(|(i, n)| i < n - 1));
    }

    fn remove_selected_entry(&self) {
        if let Some((model, iter, _)) = self.selected() {
            model.remove(&iter);
        }
    }

    fn move_selected_entry(&self, offset: i32) {
        let Some((model, iter, position)) = self.selected() else { return };
        if let Some(other) = model.iter_nth_child(None, position + offset) {
            model.swap(&iter, &other);
        }
    }
}
