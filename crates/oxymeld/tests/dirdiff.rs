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

use adw::prelude::*;
use common::{all, colour, handle_events, show, unescape};
use gtk::{gio, glib};
use oxymeld::dirdiff::{detail, DirDiff};
use oxymeld::melddoc::{DiffRequest, MeldDocExt};
use oxymeld::tree::{Colours, Pane, TreeRow};
use oxymeld::treeview::FileTree;
use oxymeld::ui::msgarea::MsgAreaController;
use oxymeld::{settings, style};
use oxymeld_core::task::Step;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::fmt::{Display, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;

const START: i64 = 1_600_000_000;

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
    window: adw::Window,
    doc: DirDiff,
    views: Vec<FileTree>,
}

/// Answer dialogs, alternately in different ways.
fn answer(log: &Rc<Log>) -> glib::SourceId {
    let (log, count) = (log.clone(), Cell::new(0));
    glib::timeout_add_local(std::time::Duration::from_millis(20), move || {
        for window in gtk::Window::list_toplevels() {
            let Ok(window) = window.downcast::<adw::Window>() else { continue };
            let Some(dialog) = window.visible_dialog().and_downcast::<adw::AlertDialog>() else {
                continue;
            };
            count.set(count.get() + 1);
            let mut text = unescape(&dialog.body());
            // The first of several folders that cannot be read
            if let (Some(start), Some(end)) = (text.find("directory '"), text.rfind('\'')) {
                text.replace_range(start + 9..=end, "");
            }
            log.print(format!("dialog {} | {text}", show(dialog.heading())));
            // An error message can only be closed.
            let yes = dialog.default_response();
            let answers = ["replace", "delete"].into_iter().find(|name| dialog.has_response(name));
            let cancel = count.get() % 3 == 1;
            let answer = answers.filter(|_| !cancel).unwrap_or("cancel");
            assert!(yes.is_none());
            dialog.emit_by_name::<()>("response", &[&answer]);
            dialog.force_close();
            break;
        }
        glib::ControlFlow::Continue
    })
}

impl Side {
    fn open(log: &Rc<Log>, panes: usize) -> Side {
        let window = adw::Window::builder().default_width(900).default_height(600).build();
        let doc = DirDiff::new(panes);
        window.set_content(Some(&doc));
        window.present();
        let views = doc.trees().to_vec();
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
            handle_events();
            if !scheduler.tasks_pending() {
                if !self.doc.is_busy() && self.window.visible_dialog().is_none() {
                    return;
                }
                // Wait for the answer to a dialog.
                glib::MainContext::default().iteration(true);
                continue;
            }
            if let Step::Status(status) = scheduler.iteration() {
                if last.as_ref() != Some(&status) {
                    self.log.print(format!("status {status}"));
                    last = Some(status);
                }
            }
        }
    }

    fn act(&self, op: &str, args: &[&str]) {
        // Nothing can be done behind a dialog.
        while self.window.visible_dialog().is_some() {
            glib::MainContext::default().iteration(true);
        }
        let store = self.doc.store();
        match op {
            "select" | "touch" | "labels" if store.root().is_none() => {}
            "select" => {
                let view = &self.views[args[0].parse::<usize>().unwrap()];
                let rows: Vec<TreeRow> = store.visible_rows().collect();
                self.views.iter().for_each(|v| v.unselect_all());
                let chosen = args[1..]
                    .iter()
                    .map(|i| rows[i.parse::<usize>().unwrap() % rows.len()].clone());
                let chosen: Vec<_> = chosen.collect();
                view.set_cursor(&chosen[0]);
                assert!(view.view().grab_focus() && view.is_focused());
                view.select(&chosen);
            }
            "action" => {
                let imp = self.doc.implementation();
                imp.base().unwrap().view_action_group.activate_action(args[0], None);
            }
            "touch" => {
                let row = self.views[0].selected().into_iter().next();
                let row = row.or_else(|| store.root()).unwrap();
                for path in row.paths().into_iter().flatten() {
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
                if let Some(row) = self.views[0].cursor() {
                    self.views[0].activate(&row);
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
        let store = self.doc.store();
        let mut rows = Vec::new();
        collect(store.root(), &mut rows);
        let expanded = |line: &mut String| {
            line.push_str(" expanded");
            // The rows that a view would show as expanded if they were visible
            for row in rows.iter().filter(|row| row.has_children() && store.is_expanded(row)) {
                let _ = write!(line, " {}", place(row));
            }
        };
        for (i, view) in self.views.iter().enumerate() {
            let mut line = format!("view {i}");
            if view.is_focused() && store.root().is_some() {
                let _ = write!(line, " cursor {}", show(view.cursor().as_ref().map(place)));
                line += " selected";
                for row in view.selected() {
                    let _ = write!(line, " {}", place(&row));
                }
            }
            expanded(&mut line);
            print(line);
        }
        let quoted = |f: &Option<gio::File>| {
            pyre::repr_str(&f.as_ref().unwrap().path().unwrap().to_string_lossy())
        };
        let files: Vec<_> = imp.comparison().unwrap().1.iter().map(quoted).collect();
        print(format!("comparison [{}]", files.join(", ")));
        // The original goes through the panes from the last to the first.
        for area in all::<MsgAreaController>(&self.doc).into_iter().rev() {
            // Labels are in the message and in its buttons.
            let buttons: Vec<gtk::Button> = all(&area);
            let in_buttons: HashSet<gtk::Label> = buttons.iter().flat_map(all).collect();
            for label in all::<gtk::Label>(&area).iter().filter(|l| !in_buttons.contains(*l)) {
                print(format!("message {}", label.text()));
            }
            for button in buttons {
                print(format!("button {}", show(button.label())));
            }
        }
        for row in &rows {
            for pane in 0..self.views.len() {
                let state = show(row.state(pane).map(|s| s as i32));
                let file = show(row.path(pane).map(|p| p.to_str().unwrap().to_owned()));
                let cells = cells(&row.pane(pane));
                print(format!("row {} {pane} {file} {state} {cells}", place(row)));
            }
        }
        dump_files(&self.log, Path::new(&self.log.folder));
    }
}

fn place(row: &TreeRow) -> String {
    row.place().iter().map(u32::to_string).collect::<Vec<_>>().join(":")
}

/// A row and all rows in it.
fn collect(row: Option<TreeRow>, rows: &mut Vec<TreeRow>) {
    let Some(row) = row else { return };
    rows.push(row.clone());
    row.children().for_each(|child| collect(Some(child), rows));
}

/// All that the cells of a row show.
fn cells(pane: &Pane) -> String {
    use glib::translate::IntoGlib;
    let colours = Colours::new();
    let (icon, tint) = colours.icon(pane);
    let is_dir = matches!(icon, Some("folder" | "symbolic-link-symbolic"));
    let markup = pane.markup();
    let style = pane.state.filter(|_| markup.is_some()).map(|s| colours.text_style(s));
    let mut out = vec![show(icon), show(pane.emblem()), colour(tint)];
    out.push(colour(style.and_then(|s| s.foreground)));
    out.push(style.map_or(0, |s| s.style.into_glib()).to_string());
    out.push(style.map_or(0, |s| s.weight.into_glib()).to_string());
    out.push(style.map_or(0, |s| s.strikethrough as i32).to_string());
    let markup = markup.unwrap_or_default();
    out.push(gtk::pango::parse_markup(&markup, '\0').unwrap().1.into());
    // The original has the permissions before the ISO time.
    for column in [0, 1, 3, 2] {
        let text = detail(pane, column);
        out.push(match column {
            0 if is_dir && !text.is_empty() => "size".to_owned(),
            1 | 2 if !text.is_empty() && !text.contains("2020") => "now".to_owned(),
            _ => text,
        });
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
        // The original forgets what is selected when it shows the new state of files.
        let is_change = ["copy", "delete"].iter().any(|s| title.contains(&format!("folder-{s}")));
        let without_selection = |line: &String| {
            let words: Vec<&str> = line.split(' ').collect();
            match words[0] {
                "action" if is_change => [&words[..2], &words[3..]].concat().join(" "),
                "view" if is_change => {
                    let expanded = words.iter().position(|w| *w == "expanded").unwrap();
                    [&words[..2], &words[expanded..]].concat().join(" ")
                }
                // The original has no cursor in another pane than the first after a scan.
                "view" if line.contains(" selected expanded") => {
                    [&words[..2], &words[5..]].concat().join(" ")
                }
                _ => line.clone(),
            }
        };
        let lines: Vec<String> = lines.iter().map(without_selection).collect();
        let new_lines: Vec<String> = new_lines.iter().map(without_selection).collect();
        if lines != new_lines {
            println!("seed {seed}: different after {title}");
            let both = lines.iter().zip(&new_lines).filter(|(a, b)| a != b).take(4);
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
    drop(side.doc.implementation().on_delete_event());
    let weak = side.doc.downgrade();
    side.window.destroy();
    drop(side);
    handle_events();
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
            glib::MainContext::default().iteration(false);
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
        drop(side.doc.implementation().on_delete_event());
        while !closed.get() {
            glib::MainContext::default().iteration(true);
        }
        let weak = side.doc.downgrade();
        side.window.destroy();
        drop(side);
        handle_events();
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
    adw::init().unwrap();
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
