// SPDX-FileCopyrightText: The Meld authors
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/accelerators.py` of Meld 3.24.1.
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

//! Keyboard shortcuts of actions; a port of `meld/accelerators.py`.

use crate::platform::accelerator;
use gtk::prelude::*;

const ACCELERATORS: &[(&str, &[&str])] = &[
    ("app.quit", &["<Primary>Q"]),
    ("app.help", &["F1"]),
    ("app.preferences", &["<Primary>comma"]),
    ("view.find", &["<Primary>F"]),
    ("view.find-next", &["<Primary>G", "F3"]),
    ("view.find-previous", &["<Primary><Shift>G", "<Shift>F3"]),
    ("view.find-replace", &["<Primary>H"]),
    ("view.go-to-line", &["<Primary>I"]),
    ("view.next-change", &["<Alt>Down", "<Alt>KP_Down", "<Primary>D"]),
    ("view.next-pane", &["<Alt>Page_Down"]),
    ("view.open-external", &["<Primary><Shift>O"]),
    ("view.previous-change", &["<Alt>Up", "<Alt>KP_Up", "<Primary>E"]),
    ("view.previous-pane", &["<Alt>Page_Up"]),
    ("view.redo", &["<Primary><Shift>Z"]),
    ("view.refresh", &["<Primary>R", "F5"]),
    ("view.save", &["<Primary>S"]),
    ("view.save-all", &["<Primary><Shift>L"]),
    ("view.save-as", &["<Primary><Shift>S"]),
    ("view.undo", &["<Primary>Z"]),
    ("win.close", &["<Primary>W"]),
    ("win.gear-menu", &["F10"]),
    ("win.filter-menu", &["F8"]),
    ("win.fullscreen", &["F11"]),
    ("win.new-tab", &["<Primary>N"]),
    ("win.show-help-overlay", &["<Primary>question"]),
    ("win.stop", &["Escape"]),
    ("view.file-previous-conflict", &["<Primary>J"]),
    ("view.file-next-conflict", &["<Primary>K"]),
    ("view.file-push-left", &["<Alt>Left"]),
    ("view.file-push-right", &["<Alt>Right"]),
    ("view.file-pull-left", &["<Alt><Shift>Right"]),
    ("view.file-pull-right", &["<Alt><Shift>Left"]),
    ("view.file-copy-left-up", &["<Alt>bracketleft"]),
    ("view.file-copy-right-up", &["<Alt>bracketright"]),
    ("view.file-copy-left-down", &["<Alt>semicolon"]),
    ("view.file-copy-right-down", &["<Alt>quoteright"]),
    ("view.file-delete", &["<Alt>Delete", "<Alt>KP_Delete"]),
    ("view.show-overview-map", &["F9"]),
    ("view.folder-copy-left", &["<Alt>Left"]),
    ("view.folder-copy-right", &["<Alt>Right"]),
    ("view.vc-commit", &["<Primary>M"]),
    ("view.vc-console-visible", &["F9"]),
    ("view.swap-2-panes", &["<Alt>backslash"]),
];

pub fn register_accels(app: &impl IsA<gtk::Application>) {
    for (action, accels) in ACCELERATORS {
        let accels: Vec<String> = accels.iter().map(|a| accelerator(a)).collect();
        let accels: Vec<&str> = accels.iter().map(|a| &a[..]).collect();
        app.set_accels_for_action(action, &accels);
    }
}
