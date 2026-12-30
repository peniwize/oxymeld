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

//! Checks that recent comparisons can be shared with the original, both ways.

mod common;

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gio, glib};
use oxymeld::recent::{recent_comparisons, RecentType};
use oxymeld::ui::recentselector::RecentSelector;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

fn run_events(milliseconds: u64) {
    let end = std::time::Instant::now() + std::time::Duration::from_millis(milliseconds);
    while std::time::Instant::now() < end {
        gtk::main_iteration_do(false);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

fn main() {
    common::init();
    oxymeld::register_resources().unwrap();
    // Not on a tmpfs, whose files are not remembered
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("recent é;%");
    std::fs::create_dir_all(&dir).unwrap();
    let paths = ["one", "two", "three"].map(|n| dir.join(n));
    for path in &paths {
        std::fs::write(path, "").unwrap();
    }
    let files = paths.each_ref().map(gio::File::for_path);
    let uris = files.each_ref().map(|f| f.uri().to_string());

    let store = glib::user_data_dir().join("oxymeld");
    std::fs::create_dir_all(&store).unwrap();
    std::fs::write(store.join("recent-old.meldcmp"), "").unwrap();
    let recent = recent_comparisons();
    let stored = || std::fs::read_dir(&store).unwrap().count();
    assert_eq!(stored(), 0, "a file without an entry is removed");
    recent.add_comparison(RecentType::File, &files[..2]);
    recent.add_comparison(RecentType::VersionControl, &[gio::File::for_path(&dir)]);
    recent.add_comparison(RecentType::File, &[gio::File::for_path("/dev/shm/x")]);
    run_events(700);
    recent.add_comparison(RecentType::File, &files[..2]);
    assert_eq!(stored(), 2, "no second file for the same comparison");
    run_events(700);

    let manifest_dir = env!("CARGO_MANIFEST_DIR");
    let python = std::process::Command::new("python3")
        .args(["-B", &format!("{manifest_dir}/tests/recent.py")])
        .arg(format!("{manifest_dir}/../../reference/meld-3.24.1"))
        .args(&paths)
        .output()
        .unwrap();
    assert!(python.status.success(), "{}", String::from_utf8_lossy(&python.stderr));
    let mut lines: Vec<_> = std::str::from_utf8(&python.stdout).unwrap().lines().collect();
    lines.sort();
    let folder = gio::File::for_path(&dir).uri();
    let expected = [
        format!("File | one : two | File comparison/{0}, {1} | True | {0} {1}", uris[0], uris[1]),
        format!(
            "Version control | Version control: {} | Version control comparison/{folder} | True | {folder}",
            dir.display()
        ),
    ];
    assert_eq!(lines, expected);

    // What the original has added
    run_events(700);
    let items = gtk::RecentManager::default().unwrap().items();
    let merge = items.iter().find(|i| i.display_name().is_some_and(|n| n == "one : two : three"));
    let merge_uri = merge.expect("added by the original").uri().unwrap();
    let (kind, found) = recent.read(&merge_uri).unwrap();
    assert_eq!(kind, RecentType::Merge);
    assert!(found.iter().zip(&files).all(|(a, b)| a.equal(b)) && found.len() == 3);

    // The selector shows them, and filters by name.
    let selector: RecentSelector = glib::Object::new();
    let popover = gtk::Popover::new(None::<&gtk::Widget>);
    popover.add(&selector);
    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    let button = gtk::MenuButton::new();
    button.set_popover(Some(&popover));
    window.add(&button);
    window.show_all();
    popover.show_all();
    popover.popup();
    run_events(500);
    let imp = selector.imp();
    assert_eq!(imp.recent_chooser.uris().len(), 3);
    imp.search_entry.set_text("THREE");
    run_events(500);
    assert_eq!(imp.recent_chooser.uris(), std::slice::from_ref(&merge_uri));
    let opened = Rc::new(RefCell::new(None));
    let log = opened.clone();
    selector.connect_local("open-recent", false, move |args| {
        log.replace(Some(args[1].get::<String>().unwrap()));
        None
    });
    imp.recent_chooser.set_current_uri(&merge_uri).unwrap();
    run_events(50);
    assert!(imp.open_button.is_sensitive());
    imp.open_button.emit_clicked();
    assert_eq!(opened.borrow().as_deref(), Some(&*merge_uri));
    println!("recent: ok");
}
