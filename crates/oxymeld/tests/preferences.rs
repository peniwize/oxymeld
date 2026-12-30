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

//! Does the same with the preferences as the original (see preferences.py), and compares the
//! changes of the settings and the state of the widgets.

mod common;

use adw::prelude::*;
use gtk::{glib, pango};
use oxymeld::ui::listwidget::SettingsList;
use oxymeld::{preferences, settings, style};
use std::cell::RefCell;
use std::collections::HashMap;
use std::process::{Command, Stdio};
use std::rc::Rc;

const SEEDS: u32 = 4;
const OPERATIONS: u32 = 400;

/// The names of the widgets of the original, and the titles of the rows
const ROWS: [(&str, &str); 26] = [
    ("checkbutton_break_commit_lines", "Automatically _break lines at right margin on commit"),
    ("checkbutton_default_font", "_Use the system fixed width font"),
    ("checkbutton_folder_filter_text", "Apply text filters during folder comparisons"),
    ("checkbutton_highlight_current_line", "Highlight _current line"),
    (
        "checkbutton_ignore_blank_lines",
        "Trim blank line differences from the start and end of changes",
    ),
    ("checkbutton_ignore_symlinks", "Ignore symbolic links"),
    ("checkbutton_prefer_dark_theme", "Prefer dark theme"),
    ("checkbutton_shallow_compare", "C_ompare files based only on size and timestamp"),
    ("checkbutton_show_commit_margin", "Show _right margin at"),
    ("checkbutton_show_line_numbers", "Show _line numbers"),
    ("checkbutton_show_overview_map", "Show overview map"),
    ("checkbutton_show_whitespace", "Show w_hitespace"),
    ("checkbutton_spaces_instead_of_tabs", "_Insert spaces instead of tabs"),
    ("checkbutton_use_syntax_highlighting", "Use s_yntax highlighting"),
    ("checkbutton_wrap_text", "Enable text _wrapping"),
    ("checkbutton_wrap_word", "Do not _split words over two lines"),
    ("combo_file_order", "_Order when comparing file revisions"),
    ("combo_merge_order", "Order when _merging files"),
    ("combo_overview_map", "Overview map style"),
    ("combo_timestamp", "_Timestamp resolution"),
    ("combobox_style_scheme", "Syntax highlighting color scheme"),
    ("custom_edit_command_entry", "Edito_r command"),
    ("fontpicker", "_Editor font"),
    ("spinbutton_commit_margin", "Show _right margin at"),
    ("spinbutton_tabsize", "_Tab width"),
    ("system_editor_checkbutton", "Use _default system editor"),
];
const LISTS: [&str; 3] = ["ColumnList0", "FilterList0", "FilterList1"];

/// The widget and everything in it that has the given type
fn find<T: IsA<gtk::Widget>>(widget: &impl IsA<gtk::Widget>) -> Vec<T> {
    let widget = widget.upcast_ref::<gtk::Widget>();
    let mut found: Vec<T> = widget.clone().downcast().into_iter().collect();
    let mut child = widget.first_child();
    while let Some(widget) = child {
        found.extend(find(&widget));
        child = widget.next_sibling();
    }
    found
}

fn find_one<T: IsA<gtk::Widget>>(widget: &impl IsA<gtk::Widget>) -> T {
    find(widget).into_iter().next().unwrap()
}

fn labels(row: &adw::ComboRow) -> Vec<String> {
    let model = row.model().and_downcast::<gtk::StringList>().unwrap();
    (0..model.n_items()).map(|i| model.string(i).unwrap().into()).collect()
}

struct Tester {
    window: adw::ApplicationWindow,
    dialog: Option<adw::PreferencesDialog>,
}

impl Tester {
    fn new() -> Self {
        let window = adw::ApplicationWindow::builder().build();
        window.present();
        Self { window, dialog: None }
    }

    fn dialog(&self) -> &adw::PreferencesDialog {
        self.dialog.as_ref().unwrap()
    }

    fn row(&self, name: &str) -> adw::PreferencesRow {
        let title = ROWS.iter().find(|(n, _)| *n == name).unwrap().1;
        let mut rows = find::<adw::PreferencesRow>(self.dialog());
        rows.retain(|r| r.title() == title);
        assert_eq!(rows.len(), 1, "{title}");
        rows.remove(0)
    }

    fn list(&self, name: &str) -> SettingsList {
        find(self.dialog()).swap_remove(LISTS.iter().position(|n| *n == name).unwrap())
    }

    fn list_rows(&self, name: &str) -> Vec<gtk::ListBoxRow> {
        find(&self.list(name))
    }

    fn show(&self, log: &RefCell<Vec<String>>) {
        let mut log = log.borrow_mut();
        for name in LISTS {
            for row in self.list_rows(name) {
                let check: gtk::CheckButton = find_one(&row);
                let active = check.is_active() as i32;
                log.push(match &find::<gtk::Entry>(&row)[..] {
                    [] => format!("{name} {active} {}", check.label().unwrap()),
                    [label, pattern] => {
                        let valid = check.get_sensitive();
                        assert_eq!(valid, pattern.secondary_icon_name().is_none());
                        let (label, pattern) = (label.text(), pattern.text());
                        format!("{name} {label} {active} {pattern} {}", valid as i32)
                    }
                    _ => panic!("{name}"),
                });
            }
        }
        for (name, _) in ROWS {
            let row = self.row(name);
            let sensitive = row.is_sensitive() as i32;
            if let Some(row) = row.downcast_ref::<adw::ComboRow>() {
                log.push(format!("{name} {}", labels(row)[row.selected() as usize]));
            } else if let Some(row) = row.downcast_ref::<adw::EntryRow>() {
                log.push(format!("{name} {} {sensitive}", row.text()));
            } else if name.starts_with("spin") {
                let button: gtk::SpinButton = find_one(&row);
                log.push(format!("{name} {} {}", button.value(), button.is_sensitive() as i32));
            } else if name == "fontpicker" {
                let font = find_one::<gtk::FontDialogButton>(&row).font_desc().unwrap();
                log.push(format!("{name} {font} {sensitive}"));
            } else {
                let switch: gtk::Switch = find_one(&row);
                log.push(format!("{name} {} {sensitive}", switch.is_active() as i32));
            }
        }
    }

    fn run(&mut self, op: &[&str]) {
        match *op {
            ["open"] => {
                preferences::show(Some(self.window.upcast_ref()));
                let dialog = self.window.visible_dialog().unwrap();
                // Only one is shown.
                preferences::show(Some(self.window.upcast_ref()));
                assert_eq!(self.window.dialogs().n_items(), 1);
                self.dialog = dialog.downcast().ok();
            }
            ["close"] => {
                let dialog = self.dialog.take().unwrap();
                assert!(dialog.close());
                let weak = dialog.downgrade();
                drop(dialog);
                common::wait_until(|| weak.upgrade().is_none());
            }
            ["set", key, value] => {
                let value = glib::Variant::parse(None, value).unwrap();
                settings::settings().set_value(key, &value).unwrap();
            }
            ["toggle", name] => {
                let switch: gtk::Switch = find_one(&self.row(name));
                switch.set_active(!switch.is_active());
            }
            ["value", name, value] => {
                let button: gtk::SpinButton = find_one(&self.row(name));
                button.set_value(value.parse().unwrap());
            }
            ["text", name, text] => {
                self.row(name).downcast::<adw::EntryRow>().unwrap().set_text(text);
            }
            ["font", name, font] => {
                let button: gtk::FontDialogButton = find_one(&self.row(name));
                button.set_font_desc(&pango::FontDescription::from_string(font));
            }
            ["active", name, label] => {
                let row: adw::ComboRow = self.row(name).downcast().unwrap();
                row.set_selected(labels(&row).iter().position(|l| l == label).unwrap() as u32);
            }
            ["click", name, "add"] => {
                let group = self.list(name).ancestor(adw::PreferencesGroup::static_type()).unwrap();
                let group: adw::PreferencesGroup = group.downcast().unwrap();
                find_one::<gtk::Button>(&group.header_suffix().unwrap()).emit_clicked();
            }
            ["click", name, button, row] => {
                let tooltip = match button {
                    "move_up" => "Move item up",
                    "move_down" => "Move item down",
                    _ => "Remove selected filter",
                };
                let row = &self.list_rows(name)[row.parse::<usize>().unwrap()];
                let mut buttons = find::<gtk::Button>(row).into_iter();
                let button = buttons.find(|b| b.tooltip_text().as_deref() == Some(tooltip));
                let button = button.unwrap();
                if button.get_sensitive() {
                    button.emit_clicked();
                }
            }
            ["cell-toggle", name, row, _] => {
                let row = &self.list_rows(name)[row.parse::<usize>().unwrap()];
                let button: gtk::CheckButton = find_one(row);
                button.set_active(!button.is_active());
            }
            ["edit", name, row, column, text] => {
                let row = &self.list_rows(name)[row.parse::<usize>().unwrap()];
                let entry = &find::<gtk::Entry>(row)[column.parse::<usize>().unwrap() - 1];
                entry.set_text(text);
                entry.emit_activate();
            }
            _ => panic!("{op:?}"),
        }
    }
}

fn original(seed: u32) -> std::process::Child {
    let dir = env!("CARGO_MANIFEST_DIR");
    Command::new("python3")
        .args(["-B", &format!("{dir}/tests/preferences.py")])
        .arg(format!("{dir}/../../reference/meld-3.24.1"))
        .args([seed.to_string(), OPERATIONS.to_string()])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap()
}

fn main() {
    common::init();
    let originals: Vec<_> = (0..SEEDS).map(original).collect();
    gtk::Settings::default().unwrap().set_gtk_enable_animations(false);
    oxymeld::register_resources().unwrap();
    style::add_search_path();
    settings::create_settings().unwrap();
    let s = settings::settings();
    let log = Rc::new(RefCell::new(Vec::new()));
    let changes = log.clone();
    let keys = s.settings_schema().unwrap().list_keys();
    let stored = keys.iter().map(|key| (key.to_string(), s.value(key).print(false)));
    let stored = RefCell::new(stored.collect::<HashMap<_, _>>());
    let handler = s.connect_changed(None, move |s, key| {
        let value = s.value(key).print(false);
        if stored.borrow_mut().insert(key.to_owned(), value.clone()).as_ref() != Some(&value) {
            changes.borrow_mut().push(format!("setting {key} {value}"));
        }
    });
    let mut lines = 0;
    let mut changed = 0;
    for (seed, python) in originals.into_iter().enumerate() {
        let output = python.wait_with_output().unwrap();
        assert!(output.status.success());
        let expected = String::from_utf8(output.stdout).unwrap();
        let mut tester = Tester::new();
        // Everything up to the next operation is what the last one did.
        for block in expected.split("\n>\t").map(|b| b.trim_start_matches(">\t")) {
            let mut expected = block.lines();
            let op: Vec<_> = expected.next().unwrap().split('\t').collect();
            let expected: Vec<_> = expected.collect();
            tester.run(&op);
            if op[0] != "close" {
                tester.show(&log);
            }
            let got = log.take();
            if got != expected {
                let added = got.iter().filter(|l| !expected.contains(&l.as_str()));
                added.for_each(|line| println!("got      {line}"));
                let missing = expected.iter().filter(|l| !got.iter().any(|g| g == **l));
                missing.for_each(|line| println!("expected {line}"));
                panic!("seed {seed}, {op:?}: {} and {} lines", got.len(), expected.len());
            }
            lines += got.len();
            changed += got.iter().filter(|l| l.starts_with("setting")).count();
        }
        tester.run(&["close"]);
        tester.window.destroy();
        // The next one starts with the defaults again.
        for key in &keys {
            s.reset(key);
        }
        log.take();
    }
    s.disconnect(handler);

    // The original does not accept this input, since its check raises an exception.
    let mut tester = Tester::new();
    tester.run(&["open"]);
    tester.run(&["edit", "FilterList0", "0", "2", "[]"]);
    tester.show(&log);
    assert!(log.borrow().contains(&"FilterList0 Backups 1 [] 0".to_owned()));
    tester.run(&["close"]);

    // Values that are not offered are kept, where the original stores the first one.
    s.set_int("folder-time-resolution", 12345).unwrap();
    s.set_string("style-scheme", "missing").unwrap();
    tester.run(&["open"]);
    log.take();
    tester.show(&log);
    for line in ["combo_timestamp 12345", "combobox_style_scheme missing"] {
        assert!(log.borrow().iter().any(|l| l == line), "{line}");
    }
    tester.run(&["active", "combo_timestamp", "2s (VFAT)"]);
    assert_eq!(s.int("folder-time-resolution"), 2_000_000_000);
    assert_eq!(s.string("style-scheme"), "missing");
    println!(
        "{} operations: {changed} changes of settings, {lines} lines equal",
        SEEDS * OPERATIONS
    );
}
