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

//! Tests the tabs of the window, what it shows for the current one, and its saved size.

mod common;

use adw::prelude::*;
use common::{all, run_events, wait_until};
use gtk::{gio, glib};
use oxymeld::filediff::FileDiff;
use oxymeld::melddoc::{MeldDoc, MeldDocExt};
use oxymeld::window::MeldWindow;
use oxymeld::{settings, style};
use std::path::Path;

fn activate(window: &MeldWindow, action: &str) {
    WidgetExt::activate_action(window, action, None).unwrap();
}

/// The names of the filter menus that are shown.
fn filters(window: &MeldWindow) -> Vec<String> {
    let buttons = all::<gtk::MenuButton>(window).into_iter();
    let labels = buttons.filter_map(|b| b.label()).map(String::from);
    labels.filter(|label| label.ends_with("Filters")).collect()
}

fn is_busy(window: &MeldWindow) -> bool {
    window.lookup_action("stop").unwrap().is_enabled()
}

/// The tabs, and what the window shows for them.
fn tabs(window: &MeldWindow, dir: &Path) {
    let file = |name: &str| Some(gio::File::for_path(dir.join(name)));
    let title = || window.title().unwrap().to_string();
    assert_eq!((title(), filters(window)), ("Oxymeld".to_owned(), vec![]));
    assert!(!window.has_pages());

    let first = window.append_filediff(&[file("one/a"), file("two/a")], &[], None, None);
    wait_until(|| !is_busy(window));
    let first_title = title();
    assert_eq!(first_title, "[one] a — [two] a");
    // Several comparisons that are opened do not hide the first one, nor change the title.
    let second = window.append_filediff(&[file("one/b"), file("two/a")], &[], None, None);
    let folders = window.append_dirdiff(&[file("one"), file("two")], false);
    wait_until(|| !is_busy(window));
    assert_eq!(window.current_page().unwrap(), first.clone().upcast::<MeldDoc>());
    assert_eq!((title(), filters(window)), (first_title.clone(), vec!["Text Filters".to_owned()]));

    // The page to choose files is shown at once, and has no actions.
    assert!(WidgetExt::activate_action(window, "view.refresh", None).is_ok());
    let chooser = window.append_new_comparison();
    assert_eq!(window.current_page().unwrap(), chooser.clone().upcast::<MeldDoc>());
    assert_eq!(title(), "New comparison");
    assert!(filters(window).is_empty());
    assert!(WidgetExt::activate_action(window, "view.refresh", None).is_err());

    window.show_page(&folders);
    assert_eq!(filters(window), ["File Filters"]);
    assert!(title().starts_with("one"), "{}", title());
    folders.emit_label_changed("new", Some("a <tip>"));
    assert_eq!(title(), "new");
    first.emit_label_changed("other", None);
    assert_eq!(title(), "new");

    let pages = [first.clone().upcast(), second.upcast(), folders.clone().upcast()];
    let pages: Vec<MeldDoc> = pages.into_iter().chain([chooser.clone().upcast()]).collect();
    let order = || -> Vec<usize> {
        let position = |page| pages.iter().position(|p| *p == page).unwrap();
        window.pages().into_iter().map(position).collect()
    };
    for (action, expected) in [
        ("win.move-tab-left", [0, 2, 1, 3]),
        ("win.move-tab-left", [2, 0, 1, 3]),
        ("win.move-tab-left", [2, 0, 1, 3]),
        ("win.move-tab-right", [0, 2, 1, 3]),
        ("win.move-tab-right", [0, 1, 2, 3]),
        ("win.move-tab-right", [0, 1, 3, 2]),
        ("win.move-tab-right", [0, 1, 3, 2]),
    ] {
        activate(window, action);
        assert_eq!(order(), expected, "{action}");
        assert_eq!(window.current_page().as_ref(), Some(&pages[2]));
    }

    // Tasks are stopped, also those of tabs that are not shown.
    activate(window, "view.refresh");
    assert!(is_busy(window));
    activate(window, "win.stop");
    let imp = folders.implementation();
    assert!(!imp.base().unwrap().scheduler.tasks_pending());
    wait_until(|| !is_busy(window));

    // A comparison that is opened from another one is shown.
    let vc = window.append_vcview(file("one").as_ref(), false);
    assert_eq!(window.current_page().unwrap(), vc.upcast::<MeldDoc>());
    assert_eq!(filters(window), ["Version Filters"]);
    wait_until(|| !is_busy(window));
    for (action, expected) in [("win.close", 4), ("win.close-tab", 3)] {
        activate(window, action);
        wait_until(|| window.pages().len() == expected);
    }
    window.show_page(&first);
    assert_eq!(title(), "other");
}

/// A file that has been saved in one tab is compared again in the others.
fn saving(window: &MeldWindow, dir: &Path) {
    let file = |name: &str| Some(gio::File::for_path(dir.join(name)));
    let folders = window.append_dirdiff(&[file("one"), file("two")], false);
    let doc = window.append_filediff(&[file("one/a"), file("two/a")], &[], None, None);
    let doc: FileDiff = doc.downcast().unwrap();
    window.show_page(&doc);
    wait_until(|| !is_busy(window));
    let states = || {
        let root = folders.store().root().unwrap();
        let row = root.children().find(|row| row.path(0).is_some_and(|p| p == *dir.join("one/a")));
        row.unwrap().state(1).unwrap()
    };
    assert_eq!(states(), oxymeld_vc::State::Modified);
    let buffer = doc.buffer(0);
    // The line end at the end of the file is not in the buffer.
    buffer.set_text("2");
    assert!(doc.view(0).grab_focus());
    activate(window, "view.save");
    wait_until(|| !is_busy(window) && !buffer.is_modified());
    wait_until(|| states() == oxymeld_vc::State::Normal);
}

/// After a menu has been closed, the user can go on typing where they were.
fn focus(window: &MeldWindow, dir: &Path) {
    let file = |name: &str| Some(gio::File::for_path(dir.join(name)));
    let doc = window.append_filediff(&[file("one/b"), file("two/b")], &[], None, None);
    let doc: FileDiff = doc.downcast().unwrap();
    window.show_page(&doc);
    wait_until(|| !is_busy(window));
    let has_focus = |widget: &gtk::Widget| {
        GtkWindowExt::focus(window).is_some_and(|w| w == *widget || w.is_ancestor(widget))
    };
    let buttons = all::<gtk::MenuButton>(window);
    let buttons: Vec<_> = buttons
        .iter()
        .filter(|b| b.is_mapped() && b.is_sensitive() && b.popover().is_some())
        .collect();
    assert!(buttons.len() > 5, "{}", buttons.len());
    for button in buttons {
        let view: gtk::Widget = doc.view(0).clone().upcast();
        // The focus stays on the button when that had it.
        for from in [&view, button.upcast_ref()] {
            assert!(from.grab_focus());
            let popover = button.popover().unwrap();
            button.popup();
            wait_until(|| popover.is_mapped());
            run_events(50);
            assert!(!has_focus(&view), "{:?}", button.tooltip_text());
            // As the Escape key does
            match all::<gtk::SearchEntry>(&popover).first() {
                Some(entry) => entry.emit_by_name::<()>("stop-search", &[]),
                None => popover.popdown(),
            }
            wait_until(|| !popover.is_mapped());
            run_events(50);
            assert!(has_focus(from), "{:?} {:?}", button.tooltip_text(), button.label());
        }
    }
}

/// Files that the desktop opens replace the page to choose files, if there is nothing else.
fn opening(dir: &Path) {
    let file = |name: &str| gio::File::for_path(dir.join(name));
    let names = |window: &MeldWindow| -> Vec<&str> {
        window.pages().iter().map(|page| page.type_().name()).collect()
    };
    let saved =
        format!("[Comparison]\ntype=Folder\nuris={};{}\n", file("one").uri(), file("two").uri());
    std::fs::write(dir.join("folders.meldcmp"), saved).unwrap();
    std::fs::write(dir.join("wrong.meldcmp"), "nothing").unwrap();
    let window = MeldWindow::default();
    window.present();
    window.append_new_comparison();
    assert!(window.open_files(&[file("wrong.meldcmp")]).is_err());
    assert_eq!(names(&window), ["NewDiffTab"]);
    window.open_files(&[file("folders.meldcmp")]).unwrap();
    wait_until(|| names(&window) == ["DirDiff"] && !is_busy(&window));
    window.open_files(&[file("one/a"), file("two/a")]).unwrap();
    wait_until(|| names(&window) == ["DirDiff", "FileDiff"] && !is_busy(&window));
    assert_eq!(window.title().unwrap(), "[one] a — [two] a");
    assert!(glib::MainContext::default().block_on(window.close_all()));
}

fn main() {
    common::init();
    oxymeld::register_resources().unwrap();
    style::add_search_path();
    settings::create_settings().unwrap();
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("tabs");
    for (name, text) in [("one/a", "1\n"), ("one/b", "1\n"), ("two/a", "2\n"), ("two/b", "1\n")] {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let window = MeldWindow::default();
    window.present();
    run_events(100);
    tabs(&window, &dir);
    saving(&window, &dir);
    focus(&window, &dir);
    opening(&dir);

    // The next window has the size of this one.
    window.set_default_size(731, 587);
    run_events(200);
    let pages: Vec<_> = window.pages().iter().map(MeldDoc::downgrade).collect();
    assert!(pages.len() > 3);
    let weak = window.downgrade();
    assert!(glib::MainContext::default().block_on(window.close_all()));
    drop(window);
    run_events(200);
    assert!(weak.upgrade().is_none(), "the window is still there");
    assert!(pages.iter().all(|page| page.upgrade().is_none()), "a document is still there");
    assert_eq!(MeldWindow::default().default_size(), (731, 587));
    println!("tabs: ok");
}
