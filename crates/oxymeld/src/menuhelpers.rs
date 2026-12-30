// SPDX-FileCopyrightText: The Meld authors
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/menuhelpers.py` of Meld 3.24.1.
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

//! A port of `meld/menuhelpers.py`.

use gtk::gio;
use gtk::prelude::*;

/// Replace the section of `menu` that has the same `id` attribute as `section`.
///
/// Returns whether there is one.
pub fn replace_menu_section(menu: &gio::Menu, section: &gio::MenuItem) -> bool {
    let id = section.attribute_value("id", None);
    let same_id = |i: &i32| id.is_some() && menu.item_attribute_value(*i, "id", None) == id;
    let Some(index) = (0..menu.n_items()).find(same_id) else { return false };
    menu.remove(index);
    menu.insert_item(index, section);
    true
}

/// A menu with these labels and actions.
pub fn menu(items: &[(String, &str)]) -> gio::Menu {
    let menu = gio::Menu::new();
    for (label, action) in items {
        menu.append(Some(label), Some(action));
    }
    menu
}
