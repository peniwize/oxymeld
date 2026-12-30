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

use gtk::glib;
use gtk::prelude::*;
use oxymeld::preferences::PreferencesDialog;
use oxymeld::{settings, style};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::process::{Command, Stdio};
use std::rc::Rc;

const SEEDS: u32 = 4;
const OPERATIONS: u32 = 400;

type Widgets = BTreeMap<String, gtk::Widget>;

fn find(widget: &gtk::Widget, found: &mut Widgets) {
    let kind = widget.type_().name();
    if kind == "FilterList" || kind == "ColumnList" {
        let number = found.keys().filter(|k| k.starts_with("FilterList")).count();
        found.insert(format!("{kind}{number}"), widget.clone());
        return;
    }
    let name = widget.dynamic_cast_ref::<gtk::Buildable>().and_then(|b| b.buildable_name());
    if let Some(name) = name.filter(|n| !n.is_empty()) {
        found.insert(name, widget.clone());
    }
    if let Some(container) = widget.downcast_ref::<gtk::Container>() {
        let mut children = Vec::new();
        container.forall(|child| children.push(child.clone()));
        children.iter().for_each(|c| find(c, found));
    }
}

fn list_parts(list: &gtk::Widget) -> Widgets {
    let mut found = Widgets::new();
    list.downcast_ref::<gtk::Container>()
        .unwrap()
        .children()
        .iter()
        .for_each(|c| find(c, &mut found));
    found
}

fn show(widgets: &Widgets, log: &RefCell<Vec<String>>) {
    let mut log = log.borrow_mut();
    for (name, w) in widgets {
        let sensitive = w.get_sensitive() as i32;
        if let Some(w) = w.downcast_ref::<gtk::ComboBox>() {
            log.push(format!("{name} {}", w.active().map_or(-1, |i| i as i32)));
        } else if let Some(w) = w.downcast_ref::<gtk::CheckButton>() {
            log.push(format!("{name} {} {sensitive}", w.is_active() as i32));
        } else if let Some(w) = w.downcast_ref::<gtk::SpinButton>() {
            log.push(format!("{name} {} {sensitive}", w.value() as i32));
        } else if let Some(w) = w.downcast_ref::<gtk::FontButton>() {
            log.push(format!("{name} {} {sensitive}", w.font().unwrap()));
        } else if let Some(w) = w.downcast_ref::<gtk::Entry>() {
            log.push(format!("{name} {} {sensitive}", w.text()));
        } else if name.starts_with("FilterList") || name.starts_with("ColumnList") {
            let parts = list_parts(w);
            let model = parts["treeview"].downcast_ref::<gtk::TreeView>().unwrap().model().unwrap();
            model.foreach(|model, _, iter| {
                let values = (0..model.n_columns()).map(|c| {
                    let value = model.value(iter, c);
                    match value.get::<bool>() {
                        Ok(value) => (value as i32).to_string(),
                        Err(_) => value.get().unwrap(),
                    }
                });
                log.push(format!("{name} {}", values.collect::<Vec<_>>().join(" ")));
                false
            });
            let s = ["remove", "move_up", "move_down"].map(|b| parts[b].get_sensitive() as i32);
            log.push(format!("{name} {} {} {}", s[0], s[1], s[2]));
        }
    }
}

struct Tester {
    dialog: Option<PreferencesDialog>,
    widgets: Widgets,
}

impl Tester {
    fn get<T: IsA<gtk::Widget>>(&self, name: &str) -> T {
        self.widgets[name].clone().downcast().unwrap()
    }

    fn run(&mut self, op: &[&str]) {
        match *op {
            ["open"] => {
                let dialog = PreferencesDialog::new(None);
                self.widgets.clear();
                find(dialog.upcast_ref(), &mut self.widgets);
                self.dialog = Some(dialog);
            }
            ["close"] => {
                let dialog = self.dialog.take().unwrap();
                let weak = dialog.downgrade();
                dialog.response(gtk::ResponseType::Close);
                self.widgets.clear();
                drop(dialog);
                assert!(weak.upgrade().is_none(), "the dialog has not been freed");
            }
            ["set", key, value] => {
                settings::settings()
                    .set_value(key, &glib::Variant::parse(None, value).unwrap())
                    .unwrap();
            }
            ["toggle", name] => {
                let button: gtk::CheckButton = self.get(name);
                button.set_active(!button.is_active());
            }
            ["value", name, value] => {
                self.get::<gtk::SpinButton>(name).set_value(value.parse().unwrap())
            }
            ["text", name, text] => self.get::<gtk::Entry>(name).set_text(text),
            ["font", name, font] => self.get::<gtk::FontButton>(name).set_font(font),
            ["active", name, index] => {
                self.get::<gtk::ComboBox>(name).set_active(Some(index.parse().unwrap()));
            }
            [op, name, ref args @ ..] => {
                let parts = list_parts(&self.widgets[name]);
                let view = parts["treeview"].downcast_ref::<gtk::TreeView>().unwrap();
                match (op, args) {
                    ("click", [button]) => {
                        if parts[*button].get_sensitive() {
                            parts[*button].emit_by_name::<()>("clicked", &[]);
                        }
                    }
                    ("select", [row]) => {
                        view.selection().select_path(&gtk::TreePath::from_string(row))
                    }
                    (_, [row, column, text @ ..]) => {
                        let column = view.column(column.parse().unwrap()).unwrap();
                        let cell = CellLayoutExt::cells(&column).pop().unwrap();
                        let model = view.model().unwrap();
                        let iter = model.iter_from_string(row).unwrap();
                        column.cell_set_cell_data(&model, &iter, false, false);
                        match text {
                            [] => cell.emit_by_name::<()>("toggled", &[row]),
                            text => cell.emit_by_name::<()>("edited", &[row, &text[0]]),
                        }
                    }
                    _ => panic!("{op}"),
                }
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
    oxymeld::register_resources().unwrap();
    style::add_search_path();
    settings::create_settings().unwrap();
    let s = settings::settings();
    let log = Rc::new(RefCell::new(Vec::new()));
    let changes = log.clone();
    let handler = s.connect_changed(None, move |s, key| {
        changes.borrow_mut().push(format!("setting {key} {}", s.value(key).print(false)));
    });
    let mut lines = 0;
    let mut changed = 0;
    for (seed, python) in originals.into_iter().enumerate() {
        let output = python.wait_with_output().unwrap();
        assert!(output.status.success());
        let expected = String::from_utf8(output.stdout).unwrap();
        let mut tester = Tester { dialog: None, widgets: Widgets::new() };
        // Everything up to the next operation is what the last one did.
        for block in expected.split("\n>\t").map(|b| b.trim_start_matches(">\t")) {
            let mut expected = block.lines();
            let op: Vec<_> = expected.next().unwrap().split('\t').collect();
            let expected: Vec<_> = expected.collect();
            tester.run(&op);
            if op[0] != "close" {
                show(&tester.widgets, &log);
            }
            let got = log.take();
            if got != expected {
                for (g, e) in got.iter().zip(&expected).filter(|(g, e)| g != e) {
                    println!("got      {g}\nexpected {e}");
                }
                panic!("seed {seed}, {op:?}: {} and {} lines", got.len(), expected.len());
            }
            lines += got.len();
            changed += got.iter().filter(|l| l.starts_with("setting")).count();
        }
        tester.run(&["close"]);
        // The next one starts with the defaults again.
        for key in s.settings_schema().unwrap().list_keys() {
            s.reset(&key);
        }
        log.take();
    }
    s.disconnect(handler);

    // The original does not accept this input, since its check raises an exception.
    let mut tester = Tester { dialog: None, widgets: Widgets::new() };
    tester.run(&["open"]);
    tester.run(&["edit", "FilterList0", "0", "2", "[]"]);
    show(&tester.widgets, &log);
    assert!(log.borrow().contains(&"FilterList0 Backups 1 [] 0".to_owned()));
    println!(
        "{} operations: {changed} changes of settings, {lines} lines equal",
        SEEDS * OPERATIONS
    );
}
