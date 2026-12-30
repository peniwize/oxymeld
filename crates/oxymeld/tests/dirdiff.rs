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

//! Compares the folder comparison with the original, on random folders with random actions.
//!
//! All that rows show, the enabled actions, messages, dialogs, the selection and the files on
//! disk must be equal after each action.  The other side is in dirdiff.py.
//!
//! MELD_SEEDS=FIRST-LAST runs other cases than the usual ones.

mod common;

use gtk::prelude::*;
use gtk::{gio, glib, TreeIter, TreePath};
use oxymeld::dirdiff::DirDiff;
use oxymeld::melddoc::{DiffRequest, MeldDocExt};
use oxymeld::treehelpers::next_sibling;
use oxymeld::{settings, style, tree::DiffTreeStore};
use oxymeld_core::task::Step;
use std::cell::{Cell, RefCell};
use std::fmt::{Display, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;

const START: i64 = 1_600_000_000;

fn walk<W: IsA<gtk::Widget>>(widget: &impl IsA<gtk::Widget>, out: &mut Vec<W>) {
    if !widget.is_visible() {
    } else if let Some(found) = widget.dynamic_cast_ref::<W>() {
        out.push(found.clone());
    } else if let Some(container) = widget.dynamic_cast_ref::<gtk::Container>() {
        container.forall(|w| walk(w, out));
    }
}

fn all<W: IsA<gtk::Widget>>(widget: &impl IsA<gtk::Widget>) -> Vec<W> {
    let mut out = Vec::new();
    walk(widget, &mut out);
    out
}

fn show<T: Display>(value: Option<T>) -> String {
    value.map_or("None".to_owned(), |v| v.to_string())
}

fn rgba(value: Option<gtk::gdk::RGBA>) -> String {
    show(value.map(|c| c.to_str()))
}

struct Log {
    folder: String,
    text: RefCell<String>,
}

impl Log {
    fn print(&self, text: impl Display) {
        let text = text.to_string().replace(&self.folder, "$TOP").replace('\n', "\\n");
        let _ = writeln!(self.text.borrow_mut(), "{text}");
    }
}

struct Side {
    log: Rc<Log>,
    window: gtk::Window,
    doc: DirDiff,
    views: Vec<gtk::TreeView>,
}

/// Answer dialogs, alternately in different ways.
fn answer(log: &Rc<Log>) -> glib::SourceId {
    let (log, count) = (log.clone(), Cell::new(0));
    glib::timeout_add_local(std::time::Duration::from_millis(20), move || {
        for window in gtk::Window::list_toplevels() {
            let Ok(dialog) = window.downcast::<gtk::MessageDialog>() else { continue };
            if !dialog.is_visible() {
                continue;
            }
            count.set(count.get() + 1);
            let mut text = show(dialog.secondary_text());
            let entities =
                [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&apos;", "'"), ("&amp;", "&")];
            for (entity, char) in entities {
                text = text.replace(entity, char);
            }
            // The first of several folders that cannot be read
            if let (Some(start), Some(end)) = (text.find("directory '"), text.rfind('\'')) {
                text.replace_range(start + 9..=end, "");
            }
            log.print(format!("dialog {} | {text}", show(dialog.text())));
            let cancel = count.get() % 3 == 1;
            dialog.response(if cancel { gtk::ResponseType::Cancel } else { gtk::ResponseType::Ok });
            break;
        }
        glib::ControlFlow::Continue
    })
}

impl Side {
    fn open(log: &Rc<Log>, panes: usize) -> Side {
        let window = gtk::Window::new(gtk::WindowType::Toplevel);
        window.set_default_size(900, 600);
        let doc = DirDiff::new(panes);
        window.add(&doc);
        window.show();
        let mut views: Vec<gtk::TreeView> = all(&doc);
        views.sort_by_key(|v| v.buildable_name());
        let l = log.clone();
        doc.connect_local("create-diff", false, move |args| {
            l.print(format!("create-diff{}", create_diff_files(args)));
            None
        });
        let l = log.clone();
        doc.connect_local("label-changed", false, move |args| {
            let text = |i: usize| show(args[i].get::<Option<String>>().unwrap());
            l.print(format!("label {} {}", text(1), text(2)));
            None
        });
        let names = ["one", "two", "three"][..panes].iter();
        let files: Vec<_> =
            names.map(|n| gio::File::for_path(format!("{}/{n}", log.folder))).collect();
        doc.set_folders(&files);
        Side { log: log.clone(), window, doc, views }
    }

    /// Do all that there is to do.
    fn run(&self) {
        let mut last = None;
        let imp = self.doc.implementation();
        let scheduler = &imp.base().unwrap().scheduler;
        loop {
            while gtk::events_pending() {
                gtk::main_iteration();
            }
            if !scheduler.tasks_pending() {
                return;
            }
            if let Step::Status(status) = scheduler.iteration() {
                if last.as_ref() != Some(&status) {
                    self.log.print(format!("status {status}"));
                    last = Some(status);
                }
            }
        }
    }

    fn visible_rows(&self, view: &gtk::TreeView) -> Vec<TreePath> {
        fn visit(
            view: &gtk::TreeView,
            model: &DiffTreeStore,
            row: Option<TreeIter>,
            rows: &mut Vec<TreePath>,
        ) {
            let mut next = row;
            while let Some(row) = next {
                let path = model.path(&row).unwrap();
                rows.push(path.clone());
                if view.row_expanded(&path) {
                    visit(view, model, model.iter_children(Some(&row)), rows);
                }
                next = next_sibling(model, &row);
            }
        }
        let mut rows = Vec::new();
        let model = self.doc.model();
        visit(view, &model, model.iter_first(), &mut rows);
        rows
    }

    fn act(&self, op: &str, args: &[&str]) {
        let model = self.doc.model();
        let none = None::<&gtk::TreeViewColumn>;
        match op {
            "select" | "touch" | "labels" if model.iter_first().is_none() => {}
            "select" => {
                let view = &self.views[args[0].parse::<usize>().unwrap()];
                let rows = self.visible_rows(view);
                view.grab_focus();
                self.views.iter().for_each(|v| v.selection().unselect_all());
                let chosen =
                    args[1..].iter().map(|i| &rows[i.parse::<usize>().unwrap() % rows.len()]);
                TreeViewExt::set_cursor(view, chosen.clone().next().unwrap(), none, false);
                chosen.for_each(|path| view.selection().select_path(path));
            }
            "action" => {
                let imp = self.doc.implementation();
                imp.base().unwrap().view_action_group.activate_action(args[0], None);
            }
            "touch" => {
                let (paths, _) = self.views[0].selection().selected_rows();
                let path = paths.first().cloned().unwrap_or_else(TreePath::new_first);
                for path in model.value_paths(&model.iter(&path).unwrap()).into_iter().flatten() {
                    let file = Path::new(&path);
                    if file.is_file() && !file.is_symlink() {
                        let permissions = std::os::unix::fs::PermissionsExt::from_mode(0o644);
                        std::fs::set_permissions(file, permissions).unwrap();
                        std::fs::write(file, "changed\n").unwrap();
                        set_time(file, START + 50);
                        self.doc.implementation().on_file_changed(path.to_str().unwrap());
                    }
                }
            }
            "auto" => {
                let doc = self.doc.downgrade();
                let imp = self.doc.implementation();
                imp.base()
                    .unwrap()
                    .scheduler
                    .add_once(move || doc.upgrade().unwrap().auto_compare());
            }
            "activate" => {
                if let Some(path) = TreeViewExt::cursor(&self.views[0]).0 {
                    let column = self.views[0].column(0).unwrap();
                    self.views[0].row_activated(&path, &column);
                }
            }
            "labels" => {
                let labels = ["", "second", "third", "fourth"].map(str::to_owned);
                self.doc.implementation().set_labels(&labels);
            }
            _ => unreachable!("{op}"),
        }
    }

    fn dump(&self) {
        let print = |text: String| self.log.print(text);
        let imp = self.doc.implementation();
        let group = &imp.base().unwrap().view_action_group;
        let mut names = group.list_actions();
        names.sort();
        for name in names {
            let state = group.action_state(&name).map(|s| s.print(false)).unwrap_or_default();
            print(format!("action {name} {} {state}", group.is_action_enabled(&name) as i32));
        }
        for (i, view) in self.views.iter().enumerate() {
            let mut line = format!("view {i} cursor {}", show(TreeViewExt::cursor(view).0));
            line += " selected";
            for path in view.selection().selected_rows().0 {
                let _ = write!(line, " {path}");
            }
            line += " expanded";
            view.map_expanded_rows(|_, path| {
                let _ = write!(line, " {path}");
            });
            print(line);
        }
        let quoted = |f: &Option<gio::File>| {
            pyre::repr_str(&f.as_ref().unwrap().path().unwrap().to_string_lossy())
        };
        let files: Vec<_> = imp.comparison().unwrap().1.iter().map(quoted).collect();
        print(format!("comparison [{}]", files.join(", ")));
        for bar in all::<gtk::InfoBar>(&self.doc) {
            for label in all::<gtk::Label>(&bar.content_area()) {
                print(format!("message {}", label.text()));
            }
            for button in all::<gtk::Button>(&bar.action_area().unwrap()) {
                print(format!("button {}", show(button.label())));
            }
        }
        let model = self.doc.model();
        self.dump_rows(&model, model.iter_first());
        dump_files(&self.log, Path::new(&self.log.folder));
    }

    fn dump_rows(&self, model: &DiffTreeStore, row: Option<TreeIter>) {
        let mut next = row;
        while let Some(row) = next {
            for (pane, view) in self.views.iter().enumerate() {
                let state = show(model.state(&row, pane).map(|s| s as i32));
                let file =
                    show(model.value_path(&row, pane).map(|p| p.to_str().unwrap().to_owned()));
                let path = model.path(&row).unwrap();
                self.log.print(format!(
                    "row {path} {pane} {file} {state} {}",
                    cells(view, model, &row)
                ));
            }
            self.dump_rows(model, model.iter_children(Some(&row)));
            next = next_sibling(model, &row);
        }
    }
}

/// All that the cells of a row show.
fn cells(view: &gtk::TreeView, model: &DiffTreeStore, row: &TreeIter) -> String {
    let mut out = Vec::new();
    let mut is_dir = false;
    for column in view.columns() {
        TreeViewColumnExt::cell_set_cell_data(&column, model, row, false, false);
        let title = column.title().unwrap_or_default();
        for cell in CellLayoutExt::cells(&column) {
            if cell.has_property("icon-name", None) {
                let icon = cell.property::<Option<String>>("icon-name");
                is_dir = matches!(icon.as_deref(), Some("folder" | "symbolic-link-symbolic"));
                out.push(show(icon));
                out.push(show(cell.property::<Option<String>>("emblem-name")));
                out.push(rgba(cell.property("icon-tint")));
                continue;
            }
            if title == "Name" {
                let is_set: bool = cell.property("foreground-set");
                out.push(rgba(cell.property::<Option<_>>("foreground-rgba").filter(|_| is_set)));
                let style: gtk::pango::Style = cell.property("style");
                out.push((glib::translate::IntoGlib::into_glib(style)).to_string());
                out.push(cell.property::<i32>("weight").to_string());
                out.push((cell.property::<bool>("strikethrough") as i32).to_string());
            }
            let mut text = cell.property::<Option<String>>("text").unwrap_or_default();
            if title == "Size" && is_dir && !text.is_empty() {
                text = "size".to_owned();
            }
            if text.matches(':').count() >= 2 && !text.contains("2020") {
                text = "now".to_owned();
            }
            out.push(text);
        }
    }
    out.join(" ")
}

fn set_time(path: &Path, seconds: i64) {
    let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds as u64);
    std::fs::File::options().append(true).open(path).unwrap().set_modified(time).unwrap();
}

fn create_diff_files(args: &[glib::Value]) -> String {
    let data = args[1].get::<glib::BoxedAnyObject>().unwrap();
    let DiffRequest { files, .. } = &*data.borrow::<DiffRequest>();
    let path = |f: &gio::File| f.path().unwrap().display().to_string();
    files.iter().map(|f| format!(" {}", show(f.as_ref().map(path)))).collect()
}

fn dump_files(log: &Log, folder: &Path) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    let mut paths: Vec<PathBuf> = entries.map(|e| e.unwrap().path()).collect();
    paths.sort();
    for path in &paths {
        let s = path.symlink_metadata().unwrap();
        let when = s.mtime() as f64 + s.mtime_nsec() as f64 * 1e-9;
        let when = if when < START as f64 + 1000.0 { format!("{when:?}") } else { "now".into() };
        let size = if s.is_dir() { String::new() } else { s.len().to_string() };
        let link = std::fs::read_link(path).unwrap_or_default();
        let name =
            String::from_utf8_lossy(std::os::unix::ffi::OsStrExt::as_bytes(path.as_os_str()))
                .replace('\u{fffd}', "\\udcff");
        log.print(format!("file {name} 0o{:o} {size} {when} {}", s.mode(), link.display()));
    }
    for path in paths.iter().filter(|p| p.is_dir() && !p.is_symlink()) {
        dump_files(log, path);
    }
}

/// Whether two logs are the same.  The new version does not show all status texts, as it is not
/// slowed down by showing them.
fn compare(seed: u32, expected: &str, actual: &str) -> bool {
    let sections = |text: &str| -> Vec<(String, Vec<String>, Vec<String>)> {
        let mut out = Vec::new();
        for section in text.split("== ").skip(1) {
            let mut lines = section.lines().map(str::to_owned);
            let title = lines.next().unwrap_or_default();
            let (status, others) = lines.partition(|l| l.starts_with("status "));
            out.push((title, status, others));
        }
        out
    };
    let (expected, actual) = (sections(expected), sections(actual));
    assert_eq!(expected.len(), actual.len());
    for ((title, status, lines), (_, new_status, new_lines)) in expected.iter().zip(&actual) {
        let mut rest = status.iter();
        let ordered = new_status.iter().all(|s| rest.any(|t| t == s));
        if !ordered || status.last() != new_status.last() {
            println!("seed {seed}: status texts after {title}\n{status:#?}\n{new_status:#?}");
            return false;
        }
        if lines != new_lines {
            println!("seed {seed}: different after {title}");
            let both = lines.iter().zip(new_lines).filter(|(a, b)| a != b).take(4);
            both.for_each(|(a, b)| println!("  - {a}\n  + {b}"));
            println!("  {} and {} lines", lines.len(), new_lines.len());
            return false;
        }
    }
    true
}

fn run_case(folder: &Path) {
    let ops = std::fs::read_to_string(folder.join("ops")).unwrap();
    let mut ops = ops.lines();
    let panes = ops.next().unwrap().parse().unwrap();
    let top = folder.join("rust").to_str().unwrap().to_owned();
    let log = Rc::new(Log { folder: top, text: RefCell::default() });
    let answering = answer(&log);
    let mut side = None;
    for op in ops {
        log.print(format!("== {op}"));
        let words: Vec<&str> = op.split(' ').collect();
        match words[0] {
            "set" => {
                let value = glib::Variant::parse(None, &words[2..].join(" ")).unwrap();
                settings::settings().set_value(words[1], &value).unwrap();
                continue;
            }
            "open" => side = Some(Side::open(&log, panes)),
            op => side.as_ref().unwrap().act(op, &words[1..]),
        }
        let side = side.as_ref().unwrap();
        side.run();
        side.dump();
    }
    let side = side.unwrap();
    side.doc.implementation().on_delete_event();
    let weak = side.doc.downgrade();
    unsafe { side.window.destroy() };
    drop(side);
    while gtk::events_pending() {
        gtk::main_iteration();
    }
    assert!(weak.upgrade().is_none(), "the document is still there");
    answering.remove();
    std::fs::write(folder.join("rust.txt"), &*log.text.borrow()).unwrap();
}

/// Do things while others are still being done, or have been stopped by the user.  At the end all
/// must be as in a comparison that has just been opened.
fn interrupt(folder: &Path, seed: u32) -> bool {
    let top = folder.join("rust").to_str().unwrap().to_owned();
    let log = Rc::new(Log { folder: top, text: RefCell::default() });
    let answering = answer(&log);
    let panes = std::fs::read_to_string(folder.join("ops")).unwrap()[..1].parse().unwrap();
    let mut state = seed.wrapping_mul(2654435761) | 1;
    let mut random = |n: u32| {
        // xorshift
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state % n
    };
    let side = Side::open(&log, panes);
    let imp = side.doc.implementation();
    let scheduler = &imp.base().unwrap().scheduler;
    for _ in 0..60 {
        match random(9) {
            0..=2 => {
                let pane = random(panes as u32).to_string();
                let rows = [random(50).to_string(), random(50).to_string()];
                side.act("select", &[&pane, &rows[0], &rows[1]]);
            }
            3 => scheduler.remove_all_tasks(),
            4 => side.act("action", &["refresh"]),
            5 => side.act("touch", &[]),
            i => {
                let copy = ["folder-copy-right", "folder-copy-left", "folder-delete"];
                side.act("action", &[copy[i as usize - 6]]);
            }
        }
        for _ in 0..random(12) {
            if gtk::events_pending() {
                gtk::main_iteration();
            }
            if scheduler.tasks_pending() {
                scheduler.iteration();
            }
        }
    }
    side.run();
    side.act("action", &["refresh"]);
    side.run();
    // The pane with the focus decides about the actions.
    side.act("select", &["0", "0"]);
    side.run();
    log.text.borrow_mut().clear();
    side.dump();
    let actual = log.text.take();
    let other = Side::open(&log, panes);
    other.run();
    other.act("select", &["0", "0"]);
    other.run();
    log.text.borrow_mut().clear();
    other.dump();
    let expected = log.text.take();
    for side in [side, other] {
        // Also while files are being copied
        side.act("select", &["0", "1", "2"]);
        side.act("action", &["folder-copy-right"]);
        let closed = Rc::new(Cell::new(false));
        let c = closed.clone();
        side.doc.connect_local("close", false, move |_| {
            c.set(true);
            None
        });
        side.doc.implementation().on_delete_event();
        while !closed.get() {
            gtk::main_iteration();
        }
        let weak = side.doc.downgrade();
        unsafe { side.window.destroy() };
        drop(side);
        while gtk::events_pending() {
            gtk::main_iteration();
        }
        assert!(weak.upgrade().is_none(), "the document is still there");
    }
    answering.remove();
    let is_same = expected == actual;
    if !is_same {
        println!("seed {seed}: different after being interrupted");
        let both = expected.lines().zip(actual.lines()).filter(|(a, b)| a != b).take(4);
        both.for_each(|(a, b)| println!("  - {a}\n  + {b}"));
    }
    is_same
}

fn main() {
    let dir = env!("CARGO_MANIFEST_DIR");
    let top =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("dirdiff-{}", std::process::id()));
    // Files are moved to the trash in this home directory.
    std::fs::create_dir_all(top.join("home")).unwrap();
    std::env::set_var("HOME", top.join("home"));
    common::init();
    oxymeld::register_resources().unwrap();
    style::add_search_path();
    settings::create_settings().unwrap();

    let seeds = std::env::var("MELD_SEEDS").unwrap_or_else(|_| "1-40".to_owned());
    let (first, last) = seeds.split_once('-').unwrap();
    let (first, last): (u32, u32) = (first.parse().unwrap(), last.parse().unwrap());
    let python = Command::new("python3")
        .args([
            "-B",
            &format!("{dir}/tests/dirdiff.py"),
            &format!("{dir}/../../reference/meld-3.24.1"),
        ])
        .args([top.to_str().unwrap(), &first.to_string(), &(last - first + 1).to_string()])
        .output()
        .unwrap();
    std::fs::write(top.join("python.log"), &python.stderr).unwrap();
    assert!(python.status.success(), "{}", String::from_utf8_lossy(&python.stderr));

    let mut failed = 0;
    for seed in first..=last {
        let folder = top.join(seed.to_string());
        run_case(&folder);
        let read = |name| std::fs::read_to_string(folder.join(name)).unwrap();
        failed += u32::from(!compare(seed, &read("python.txt"), &read("rust.txt")));
        failed += u32::from(!interrupt(&folder, seed));
    }
    if failed > 0 {
        println!("{failed} of {} cases differ; see {}", last - first + 1, top.display());
        std::process::exit(1);
    }
    let _ = Command::new("chmod").args(["-R", "u+rwX"]).arg(&top).status();
    std::fs::remove_dir_all(&top).unwrap();
    println!("{} cases with random folders and actions are equal", last - first + 1);
}
