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

//! Compares fonts and colours with those of the original for various settings.

mod common;

use gtk::prelude::*;
use oxymeld::{settings, style};
use sourceview4::prelude::*;
use std::cell::RefCell;
use std::fmt::Write;
use std::rc::Rc;

fn show(out: &RefCell<String>, title: &str) {
    let mut out = out.borrow_mut();
    let base = style::base_scheme_id();
    let _ = writeln!(out, "{title} {} {base}", settings::meld_settings().font());
    let (fill, line) = style::common_theme();
    for map in [fill, line] {
        let mut colours: Vec<_> = map.into_iter().collect();
        colours.sort_by_key(|c| c.0);
        for (name, c) in colours {
            let v = [c.red(), c.green(), c.blue(), c.alpha()].map(|v| (v * 1000.0).round());
            let _ = writeln!(out, "{name} {} {} {} {}", v[0], v[1], v[2], v[3]);
        }
    }
}

fn main() {
    common::init();
    let dir = env!("CARGO_MANIFEST_DIR");
    let python = std::process::Command::new("python3")
        .args(["-B", &format!("{dir}/tests/settings.py")])
        .arg(format!("{dir}/../../reference/meld-3.24.1"))
        .output()
        .unwrap();
    assert!(python.status.success(), "{}", String::from_utf8_lossy(&python.stderr));
    let expected = String::from_utf8(python.stdout).unwrap();
    style::add_search_path();
    settings::create_settings().unwrap();
    let out = Rc::new(RefCell::new(String::new()));
    let log = out.clone();
    settings::meld_settings().connect_changed(move |_, key| {
        let _ = writeln!(log.borrow_mut(), "changed {key}");
    });
    let s = settings::settings();
    show(&out, "initial");
    let manager = sourceview4::StyleSchemeManager::default().unwrap();
    let mut ids: Vec<String> = manager.scheme_ids().iter().map(|s| s.to_string()).collect();
    ids.sort();
    ids.push("missing".to_owned());
    for id in &ids {
        s.set_string("style-scheme", id).unwrap();
        for dark in [true, false] {
            s.set_boolean("prefer-dark-theme", dark).unwrap();
            show(&out, &format!("{id} {}", dark as i32));
        }
    }
    s.set_string("custom-font", "Serif Bold 17").unwrap();
    show(&out, "font");
    s.set_boolean("use-system-font", false).unwrap();
    show(&out, "font");

    let out = out.borrow();
    for (i, (got, want)) in out.lines().zip(expected.lines()).enumerate() {
        assert_eq!(got, want, "line {i}");
    }
    assert_eq!(out.lines().count(), expected.lines().count());
    println!("{} schemes, {} lines equal", ids.len(), out.lines().count());
}
