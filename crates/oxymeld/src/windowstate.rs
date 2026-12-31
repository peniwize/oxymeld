// SPDX-FileCopyrightText: 2016 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/windowstate.py` of Meld 3.24.1.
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

//! Saves and restores the size of the window; a port of `meld/windowstate.py`.

use crate::platform;
use crate::settings::load_schema;
use gtk::gio;
use gtk::prelude::*;

const WINDOW_STATE_SCHEMA: &str = "io.github.peniwize.Oxymeld.WindowState";

/// The size of the first window
const DEFAULT_SIZE: (i32, i32) = (1100, 750);

/// Restore the size of the window, and save it from now on.
pub fn bind(window: &impl IsA<gtk::Window>) {
    window.set_default_size(DEFAULT_SIZE.0, DEFAULT_SIZE.1);
    let Some(settings) = load_schema(WINDOW_STATE_SCHEMA) else { return };
    // Do not read the settings again after this.
    let flags = gio::SettingsBindFlags::DEFAULT | gio::SettingsBindFlags::GET_NO_CHANGES;
    // GTK does not change the default size while the window is maximised or fills the screen.
    let keys =
        [("width", "default-width"), ("height", "default-height"), ("is-maximized", "maximized")];
    for (key, property) in keys {
        // -1 means that there is no size yet.
        if property != "maximized" && settings.int(key) <= 0 {
            let _ = settings.set_int(key, window.property(property));
        }
        settings.bind(key, window.as_ref(), property).flags(flags).build();
    }
    if let Some((width, height)) = platform::largest_window(window.as_ref()) {
        let size = window.default_size();
        if size.0 > width || size.1 > height {
            window.set_default_size(size.0.min(width), size.1.min(height));
        }
    }
}
