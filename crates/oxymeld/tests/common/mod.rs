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
    sourceview5::init();
    // While a dialog disappears, the window behind it does not get the focus.
    gtk::Settings::default().unwrap().set_gtk_enable_animations(false);
}

use gtk::glib;
use gtk::prelude::*;
use std::fmt::Display;

/// All visible widgets of a type, but not those in other ones of that type.
#[allow(dead_code)]
pub fn all<W: IsA<gtk::Widget>>(widget: &impl IsA<gtk::Widget>) -> Vec<W> {
    fn walk<W: IsA<gtk::Widget>>(widget: &gtk::Widget, out: &mut Vec<W>) {
        if !widget.is_visible() {
        } else if let Some(found) = widget.downcast_ref::<W>() {
            out.push(found.clone());
        } else {
            let mut child = widget.first_child();
            while let Some(widget) = child {
                walk(&widget, out);
                child = widget.next_sibling();
            }
        }
    }
    let mut out = Vec::new();
    walk(widget.upcast_ref(), &mut out);
    out
}

/// Handle events until there are none.
#[allow(dead_code)]
pub fn handle_events() {
    let context = glib::MainContext::default();
    while context.pending() {
        context.iteration(false);
    }
}

#[allow(dead_code)]
pub fn show<T: Display>(value: Option<T>) -> String {
    value.map_or("None".to_owned(), |v| v.to_string())
}

/// Python's name of a colour, as the original prints it.
#[allow(dead_code)]
pub fn colour(value: Option<gtk::gdk::RGBA>) -> String {
    show(value.map(|c| c.to_str()))
}

/// The text of a dialog without what markup needs
#[allow(dead_code)]
pub fn unescape(text: &str) -> String {
    let entities =
        [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&apos;", "'"), ("&amp;", "&")];
    entities.iter().fold(text.to_owned(), |text, (entity, char)| text.replace(entity, char))
}

/// Handle events for some time.
#[allow(dead_code)]
pub fn run_events(milliseconds: u64) {
    let end = std::time::Instant::now() + std::time::Duration::from_millis(milliseconds);
    while std::time::Instant::now() < end {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// The dialog that is open.
#[allow(dead_code)]
pub fn open_dialog() -> Option<adw::AlertDialog> {
    let windows = gtk::Window::list_toplevels();
    windows.iter().find_map(|window| all::<adw::AlertDialog>(window).into_iter().next())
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
