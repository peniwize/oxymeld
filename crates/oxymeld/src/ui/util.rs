// SPDX-FileCopyrightText: 2013 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/ui/util.py` of Meld 3.24.1.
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

//! A port of `meld/ui/util.py`.

use gtk::gio;
use gtk::prelude::*;

/// Register the shortcuts given in a menu, as GtkApplication does for its own menus.
pub fn extract_accels_from_menu(
    model: &impl IsA<gio::MenuModel>,
    app: &impl IsA<gtk::Application>,
) {
    for i in 0..model.n_items() {
        let attribute =
            |name| model.item_attribute_value(i, name, None).and_then(|v| v.get::<String>());
        if let (Some(accel), Some(action)) = (attribute("accel"), attribute("action")) {
            app.set_accels_for_action(&action, &[&accel]);
        }
        for link in ["section", "submenu"] {
            if let Some(submodel) = model.item_link(i, link) {
                extract_accels_from_menu(&submodel, app);
            }
        }
    }
}
