// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.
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

use std::time::{Duration, Instant};

/// Initialise GTK on a virtual display, never on the display of the user.
pub fn init() {
    if std::env::var_os("MELD_HEADLESS").is_none() || adw::init().is_err() {
        eprintln!("Run the GUI tests with tools/test.sh meld");
        std::process::exit(1);
    }
}

/// Run the main loop until a condition is met.
#[allow(dead_code)]
#[track_caller]
pub fn wait_until(mut done: impl FnMut() -> bool) {
    let context = gtk::glib::MainContext::default();
    let end = Instant::now() + Duration::from_secs(5);
    while !done() {
        assert!(Instant::now() < end, "timeout");
        if !context.iteration(false) {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}
