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

//! Compares the version control view with the original, on random repositories with random
//! actions.
//!
//! All that rows show, the enabled actions, dialogs, comparisons to open, the console, and the
//! state of the repository must be equal after each action.  The other side is in vcview.py,
//! which first corrects known mistakes of the original, as listed there; so this does not show
//! equality with the unchanged original where one of these matters.
//!
//! MELD_SEEDS=FIRST-LAST runs other cases than the usual ones.

mod common;

use adw::prelude::*;
use common::{all, colour, handle_events, show, unescape};
use gtk::{gio, glib};
use oxymeld::melddoc::{DiffRequest, MeldDocExt};
use oxymeld::tree::{Colours, TreeRow};
use oxymeld::ui::historyentry::history;
use oxymeld::ui::pathlabel::PathLabel;
use oxymeld::vcview::{Detail, VcView};
use oxymeld::{settings, style};
use std::cell::{Cell, RefCell};
use std::fmt::{Display, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::time::{Duration, Instant};

const MESSAGES: [&str; 8] = [
    "Short",
    "ab",
    "",
    "  \n",
    "First line\n\nA paragraph that is much too long for one line, so that it has to be broken \
     somewhere, e.g. at a hyph-en.\nMore\n\n- a\n- b",
    "é 🎉 \\n\ttab",
    "First line",
    "x = y: [z]",
];

/// How many cases one Python process has to do.
const PORTION: u32 = 5;

fn boolean(value: bool) -> &'static str {
    if value {
        "True"
    } else {
        "False"
    }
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

    /// The name of a file of the user; of a temporary one the contents.
    fn describe(&self, file: &gio::File) -> String {
        let path = file.path().unwrap();
        if path.starts_with(&self.folder) {
            return path.display().to_string();
        }
        let data = std::fs::read(&path).unwrap();
        let sum = glib::compute_checksum_for_data(glib::ChecksumType::Sha1, &data).unwrap();
        let mode = path.metadata().unwrap().mode() & 0o7777;
        format!("{sum} {} 0o{mode:o}", data.len())
    }
}

/// Answer dialogs, alternately in different ways.
fn answer(log: &Rc<Log>) -> glib::SourceId {
    let (log, count, waited) = (log.clone(), Cell::new(0), Cell::new(0));
    glib::timeout_add_local(Duration::from_millis(10), move || {
        for window in gtk::Window::list_toplevels() {
            let Ok(window) = window.downcast::<adw::Window>() else { continue };
            let Some(dialog) = window.visible_dialog() else { continue };
            // The message gets the focus as soon as the dialog is shown.
            if dialog.focus().is_some_and(|w| !w.is_focus()) && waited.get() < 100 {
                waited.set(waited.get() + 1);
                continue;
            }
            waited.set(0);
            count.set(count.get() + 1);
            let count = count.get();
            let cancel = count % 5 == 2;
            if let Some(dialog) = dialog.downcast_ref::<adw::AlertDialog>() {
                let body = unescape(&dialog.body());
                log.print(format!("dialog {} | {body}", show(dialog.heading())));
                // An error message can only be closed.
                let yes = ["delete", "push", "remove"].into_iter().find(|r| dialog.has_response(r));
                let answer = yes.filter(|_| !cancel).unwrap_or("cancel");
                dialog.emit_by_name::<()>("response", &[&answer]);
                dialog.force_close();
            } else {
                answer_commit(&log, &dialog, count);
                let label = if cancel { "_Cancel" } else { "Co_mmit" };
                let buttons = all::<gtk::Button>(&dialog);
                let button = buttons.iter().find(|b| b.label().is_some_and(|l| l == label));
                button.unwrap().emit_clicked();
            }
            break;
        }
        glib::ControlFlow::Continue
    })
}

/// Show what the dialog for a commit contains, and write a message or choose an old one.
fn answer_commit(log: &Log, dialog: &adw::Dialog, count: usize) {
    for label in all::<gtk::Label>(dialog).iter().filter(|l| l.text().starts_with("(in ")) {
        log.print(format!("files {}", label.text()));
    }
    let messages = history("commit-messages");
    let quoted: Vec<_> = messages.iter().map(|text| pyre::repr_str(text)).collect();
    log.print(format!("history [{}]", quoted.join(", ")));
    let view = all::<sourceview5::View>(dialog).remove(0);
    let buffer = view.buffer();
    let text = || buffer.property::<String>("text");
    log.print(format!("prefill {} {}", text(), buffer.cursor_position()));
    // GTK 4 gives the size in pixels.
    let mut font = view.pango_context().font_description().unwrap();
    if font.is_size_absolute() {
        font.set_size((f64::from(font.size()) * 0.75).round() as i32);
    }
    log.print(format!(
        "view {} {} {} {}",
        boolean(view.property("show-right-margin")),
        view.property::<u32>("right-margin-position"),
        font.to_str(),
        boolean(view.is_focus()),
    ));
    let button = all::<gtk::MenuButton>(dialog).remove(0);
    assert_eq!(button.is_sensitive(), !messages.is_empty());
    if count % 5 == 4 && !messages.is_empty() {
        let popover = button.popover().unwrap();
        popover.popup();
        let list = find::<gtk::ListView>(&popover);
        list.emit_by_name::<()>("activate", &[&((count % messages.len()) as u32)]);
    } else if text().is_empty() || count % 2 == 1 {
        buffer.set_text(MESSAGES[count % MESSAGES.len()]);
    }
    log.print(format!("message {}", text()));
}

struct Side {
    log: Rc<Log>,
    window: adw::Window,
    doc: VcView,
    console: gtk::TextView,
    systems: gtk::DropDown,
    status: String,
    /// The last conflict that was opened
    conflict: Rc<RefCell<Option<PathBuf>>>,
}

/// The first widget of a type, also if it is not visible.
fn find<W: IsA<gtk::Widget>>(widget: &impl IsA<gtk::Widget>) -> W {
    fn visit<W: IsA<gtk::Widget>>(widget: &gtk::Widget) -> Option<W> {
        if let Some(found) = widget.downcast_ref::<W>() {
            return Some(found.clone());
        }
        let children = std::iter::successors(widget.first_child(), |w| w.next_sibling());
        children.into_iter().find_map(|child| visit(&child))
    }
    visit(widget.upcast_ref()).unwrap()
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

impl Side {
    fn open(log: &Rc<Log>, status: &str, place: &str) -> Side {
        let window = adw::Window::builder().default_width(900).default_height(600).build();
        let doc = VcView::new();
        window.set_content(Some(&doc));
        window.present();
        let conflict = Rc::new(RefCell::new(None));
        let (l, c) = (log.clone(), conflict.clone());
        doc.connect_local("create-diff", false, move |args| {
            on_create_diff(&l, args, &c);
            None
        });
        let l = log.clone();
        doc.connect_local("label-changed", false, move |args| {
            let text = |i: usize| show(args[i].get::<Option<String>>().unwrap());
            l.print(format!("tab {} {}", text(1), text(2)));
            None
        });
        let side = Side {
            log: log.clone(),
            console: find(&doc),
            systems: find(&doc),
            status: status.to_owned(),
            window,
            doc,
            conflict,
        };
        side.act("location", &[place]);
        side
    }

    /// Do all that there is to do.
    fn run(&self) {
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
            let start = Instant::now();
            scheduler.iteration();
            let time = start.elapsed();
            assert!(time < Duration::from_millis(500), "the program was blocked for {time:?}");
        }
    }

    fn rows(&self) -> Vec<TreeRow> {
        let mut rows = Vec::new();
        collect(self.doc.store().root(), &mut rows);
        rows
    }

    fn act(&self, op: &str, args: &[&str]) {
        // Nothing can be done behind a dialog.
        while self.window.visible_dialog().is_some() {
            glib::MainContext::default().iteration(true);
        }
        let imp = self.doc.implementation();
        let base = imp.base().unwrap();
        let tree = self.doc.tree();
        match op {
            "select" => {
                let rows: Vec<TreeRow> = self.doc.store().visible_rows().collect();
                let chosen = args.iter().map(|i| &rows[i.parse::<usize>().unwrap() % rows.len()]);
                let chosen: Vec<_> = chosen.cloned().collect();
                tree.unselect_all();
                tree.set_cursor(&chosen[0]);
                assert!(tree.view().grab_focus() && tree.is_focused());
                tree.select(&chosen);
            }
            "action" => base.view_action_group.activate_action(args[0], None),
            "location" => {
                let place = format!("{}/work{}", self.log.folder, args.join(" "));
                self.doc.set_location(Some(Path::new(&place)));
            }
            "touch" => {
                for row in tree.selected() {
                    let Some(file) = row.path(0).map(PathBuf::from) else { continue };
                    // With one system active, the data of another looks like ordinary files.
                    let metadata = [".git", ".hg", ".bzr", ".svn", "CVS", "_darcs"];
                    if file.iter().any(|name| metadata.iter().any(|m| name == *m)) {
                        continue;
                    }
                    if file.is_file() && !file.is_symlink() {
                        let mut f = std::fs::File::options().append(true).open(&file).unwrap();
                        std::io::Write::write_all(&mut f, b"touched\n").unwrap();
                        imp.on_file_changed(file.to_str().unwrap());
                    }
                }
            }
            "auto" => {
                let doc = self.doc.downgrade();
                base.scheduler.add_once(move || doc.upgrade().unwrap().auto_compare());
            }
            "activate" => {
                if let Some(row) = tree.cursor() {
                    tree.activate(&row);
                }
            }
            "labels" => imp.set_labels(&["first", "second"].map(str::to_owned)),
            "resolve" => {
                if let Some(path) = &*self.conflict.borrow() {
                    let can_resolve = self.doc.can_resolve();
                    self.log.print(format!("can resolve {}", boolean(can_resolve)));
                    if can_resolve {
                        self.doc.resolve(path);
                    }
                }
            }
            "system" => {
                let systems = (0..).zip(self.doc.systems());
                let usable: Vec<u32> =
                    systems.filter(|(_, (_, is_usable))| *is_usable).map(|(i, _)| i).collect();
                // None if this has been stopped before it was known
                let active = usable.iter().position(|i| *i == self.systems.selected());
                let Some(active) = active else { return };
                self.systems.set_selected(usable[(active + 1) % usable.len()]);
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
        let tree = self.doc.tree();
        let mut line = format!("cursor {} selected", show(tree.cursor().as_ref().map(place)));
        for row in tree.selected() {
            let _ = write!(line, " {}", place(&row));
        }
        line += " expanded";
        let rows = self.rows();
        for row in rows.iter().filter(|row| row.has_children() && store.is_expanded(row)) {
            let _ = write!(line, " {}", place(row));
        }
        print(line);
        for file in imp.comparison().unwrap().1 {
            print(format!("comparison {}", file.unwrap().path().unwrap().display()));
        }
        let filters = settings::settings().strv("vc-status-filters");
        print(format!("filters {}", filters.join(Some(" "))).trim_end().to_owned());
        let label: PathLabel = find(&self.doc);
        let file = label.gfile().unwrap().path().unwrap();
        let custom = label.property::<Option<String>>("custom-label");
        print(format!("name {} {}", file.display(), custom.unwrap_or_default()));

        let active = self.systems.selected();
        let mut line = format!("systems {active} {}", show(self.systems.tooltip_text()));
        for (name, is_usable) in self.doc.systems() {
            let _ = write!(line, " {name}={}", boolean(is_usable));
        }
        print(line);
        for row in &rows {
            let file = row.path(0).map(|p| p.to_str().unwrap().to_owned());
            let state = show(row.state(0).map(|s| s as i32));
            print(format!("row {} {} {state} {}", place(row), show(file), cells(&self.doc, row)));
        }
        let console = self.console.ancestor(gtk::Box::static_type()).unwrap();
        print(format!("console {}", boolean(console.is_visible())));
        self.dump_console();
        let history = std::fs::read_to_string(glib::user_config_dir().join("oxymeld/history.ini"));
        if let Ok(history) = history {
            print(format!("history file {history}"));
        }
        let shown = Command::new("sh")
            .args(["-c", &format!("exec 2>&1; {}", self.status)])
            .current_dir(format!("{}/work", self.log.folder))
            .output()
            .unwrap();
        print(format!("status {}", String::from_utf8(shown.stdout).unwrap()));
    }

    fn dump_console(&self) {
        let buffer = self.console.buffer();
        let mut start = buffer.start_iter();
        while !start.is_end() {
            let mut end = start;
            end.forward_to_tag_toggle(None::<&gtk::TextTag>);
            let tags = start.tags().into_iter().map(|tag| show(tag.name()));
            let text = buffer.text(&start, &end, true);
            self.log.print(format!("text {} {text}", tags.collect::<Vec<_>>().join(" ")));
            start = end;
        }
        buffer.set_text("");
    }

    /// Close the view, which must be freed then.
    fn close(self) {
        while self.window.visible_dialog().is_some() || self.doc.is_busy() {
            glib::MainContext::default().iteration(true);
        }
        glib::MainContext::default().block_on(self.doc.implementation().on_delete_event());
        let weak = self.doc.downgrade();
        self.window.set_content(None::<&gtk::Widget>);
        self.window.destroy();
        drop(self);
        let end = Instant::now() + Duration::from_secs(1);
        while weak.upgrade().is_some() && Instant::now() < end {
            glib::MainContext::default().iteration(false);
        }
        assert!(weak.upgrade().is_none(), "the document is still there");
    }
}

/// All that the cells of a row show.
fn cells(doc: &VcView, row: &TreeRow) -> String {
    use glib::translate::IntoGlib;
    let pane = row.pane(0);
    let colours = Colours::new();
    let (icon, tint) = colours.icon(&pane);
    let plain = |markup: &str| gtk::pango::parse_markup(markup, '\0').unwrap().1.to_string();
    let markup = pane.markup();
    let style = pane.state.filter(|_| markup.is_some()).map(|s| colours.text_style(s));
    let mut out = vec![show(icon), pane.emblem().unwrap_or_default().to_owned(), colour(tint)];
    out.push(colour(style.and_then(|s| s.foreground)));
    out.push(style.map_or(0, |s| s.style.into_glib()).to_string());
    out.push(style.map_or(0, |s| s.weight.into_glib()).to_string());
    out.push(style.map_or(0, |s| s.strikethrough as i32).to_string());
    out.push(plain(&markup.unwrap_or_default()));
    for detail in [Detail::Location, Detail::Status, Detail::Extra] {
        out.push(plain(&doc.detail(row, detail)));
    }
    out.join("|")
}

fn on_create_diff(log: &Log, args: &[glib::Value], conflict: &RefCell<Option<PathBuf>>) {
    let data = args[1].get::<glib::BoxedAnyObject>().unwrap();
    let DiffRequest { files, options } = &*data.borrow::<DiffRequest>();
    let files: Vec<_> = files.iter().map(|f| log.describe(f.as_ref().unwrap())).collect();
    log.print(format!("create-diff {}", files.join(" ")));
    let output = options.merge_output.as_ref().and_then(|f| f.path());
    let name = show(output.as_ref().map(|f| f.display()));
    log.print(format!("options {} {name}", boolean(options.auto_merge)));
    if let Some(meta) = &options.meta {
        let labels: Vec<_> = meta.labels.iter().map(|l| show(l.as_ref())).collect();
        let prompt = boolean(meta.prompt_resolve);
        log.print(format!("meta {prompt} {} {}", show(meta.tablabel.as_ref()), labels.join(" ")));
        if meta.prompt_resolve {
            assert!(meta.parent.is_some());
            conflict.replace(output);
        }
    }
}

/// Whether two logs are the same.  The new version changes the title of the tab more than once,
/// as it does not know the version control system at first.  Subversion restores files in no
/// defined order.
fn compare(seed: u32, expected: &str, actual: &str) -> bool {
    let sections = |text: &str| -> Vec<Vec<String>> {
        let section = |text: &str| {
            let (tab, others): (Vec<_>, Vec<_>) =
                text.lines().map(str::to_owned).partition(|line| line.starts_with("tab "));
            let sorted = |line: String| {
                if !line.contains("\\nRestored '") {
                    return line;
                }
                let mut parts: Vec<_> = line.split("\\n").collect();
                parts.sort_unstable();
                parts.join("\\n")
            };
            others.into_iter().chain(tab.last().cloned()).map(sorted).collect()
        };
        text.split("== ").skip(1).map(section).collect()
    };
    let (expected, actual) = (sections(expected), sections(actual));
    for (expected, actual) in expected.iter().zip(&actual) {
        if expected != actual {
            println!("seed {seed}: different after {}", expected[0]);
            for (sign, lines, others) in [("-", expected, actual), ("+", actual, expected)] {
                for line in lines.iter().filter(|line| !others.contains(line)).take(4) {
                    println!("  {sign} {line}");
                }
            }
            return false;
        }
    }
    expected.len() == actual.len()
}

fn run_case(folder: &Path) {
    let ops = std::fs::read_to_string(folder.join("ops")).unwrap();
    let mut ops = ops.lines();
    let status = ops.next().unwrap();
    let top = folder.join("rust").to_str().unwrap().to_owned();
    let log = Rc::new(Log { folder: top, text: RefCell::default() });
    let answering = answer(&log);
    for program in ["oxymeld", "meld"] {
        let _ = std::fs::remove_file(glib::user_config_dir().join(program).join("history.ini"));
    }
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
            "open" => side = Some(Side::open(&log, status, &op[5..])),
            op => side.as_ref().unwrap().act(op, &words[1..]),
        }
        let side = side.as_ref().unwrap();
        side.run();
        side.dump();
    }
    side.unwrap().close();
    answering.remove();
    std::fs::write(folder.join("rust.txt"), &*log.text.borrow()).unwrap();
}

/// Do things while others are still being done, or have been stopped by the user.  At the end all
/// must be as in a view that has just been opened.
fn interrupt(folder: &Path, seed: u32) -> bool {
    let ops = std::fs::read_to_string(folder.join("ops")).unwrap();
    let status = ops.lines().next().unwrap();
    let top = folder.join("rust").to_str().unwrap().to_owned();
    let log = Rc::new(Log { folder: top, text: RefCell::default() });
    let answering = answer(&log);
    let mut state = seed.wrapping_mul(2654435761) | 1;
    let mut random = |n: u32| {
        // xorshift
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state % n
    };
    let side = Side::open(&log, status, "");
    let imp = side.doc.implementation();
    let scheduler = &imp.base().unwrap().scheduler;
    for _ in 0..40 {
        match random(10) {
            0..=2 => {
                let rows = [random(30).to_string(), random(30).to_string()];
                side.act("select", &[&rows[0], &rows[1]]);
            }
            3 => scheduler.remove_all_tasks(),
            4 => side.act("action", &["refresh"]),
            5 => side.act("touch", &[]),
            6 => side.act("activate", &[]),
            7 => side.act("system", &[]),
            8 => {
                let toggles = ["vc-flatten", "vc-status-normal", "vc-status-unknown"];
                side.act("action", &[toggles[random(3) as usize]]);
            }
            _ => {
                let commands = ["vc-add", "vc-revert", "vc-unstage", "vc-commit", "vc-remove"];
                side.act("action", &[commands[random(5) as usize]]);
            }
        }
        for _ in 0..random(25) {
            glib::MainContext::default().iteration(false);
            if scheduler.tasks_pending() {
                scheduler.iteration();
            }
        }
    }
    side.run();
    // Another system may be active.
    while side.systems.selected() != 0 && random(50) > 0 {
        side.act("system", &[]);
        side.run();
    }
    side.act("action", &["refresh"]);
    side.run();
    side.act("select", &["0"]);
    side.run();
    side.console.buffer().set_text("");
    log.text.borrow_mut().clear();
    side.dump();
    let actual = log.text.take();
    let other = Side::open(&log, status, "");
    other.run();
    if other.systems.selected() != side.systems.selected() {
        other.systems.set_selected(side.systems.selected());
        other.run();
    }
    other.act("select", &["0"]);
    other.run();
    log.text.borrow_mut().clear();
    other.dump();
    let expected = log.text.take();
    for side in [side, other] {
        // Close it while a command is running.
        side.act("select", &["0"]);
        side.act("action", &["vc-update"]);
        for _ in 0..random(20) {
            side.doc.implementation().base().unwrap().scheduler.iteration();
        }
        side.close();
    }
    answering.remove();
    expect_no_processes();
    let is_same = expected == actual;
    if !is_same {
        println!("seed {seed}: different after being interrupted");
        let both = expected.lines().zip(actual.lines()).filter(|(a, b)| a != b).take(4);
        both.for_each(|(a, b)| println!("  - {a}\n  + {b}"));
    }
    is_same
}

/// Wait until all processes have ended, and nothing remains of them.
fn expect_no_processes() {
    let start = Instant::now();
    loop {
        let mut children = String::new();
        for thread in std::fs::read_dir("/proc/self/task").unwrap() {
            let path = thread.unwrap().path().join("children");
            children += &std::fs::read_to_string(path).unwrap_or_default();
        }
        // Except those of the other version, and those in which GTK loads pictures.
        let mut ours = children.split_whitespace().filter(|pid| {
            let name = std::fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
            !["python3", "bwrap", "glycin"].iter().any(|start| name.starts_with(start))
        });
        let Some(pid) = ours.next() else { return };
        let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
        assert!(start.elapsed() < Duration::from_secs(5), "still running: {status}");
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Things that do not work in the original.
fn special_cases(top: &Path) {
    let work = top.join("rust/work");
    std::fs::create_dir_all(&work).unwrap();
    let sh = |script: &str| {
        let done = Command::new("sh").args(["-ec", script]).current_dir(&work).output().unwrap();
        assert!(done.status.success(), "{done:?}");
    };
    // A name that is not UTF-8, and a process that keeps the output of a command open
    sh("git init -q; git config user.name Test; git config user.email test@example.org
        echo 1 > \"$(printf 'bad\\377 <&')\"; echo 1 > other; git add -A; git commit -qm first
        echo 2 >> \"$(printf 'bad\\377 <&')\"; echo 2 > other
        printf '#!/bin/sh\\nsleep 7 &\\necho from the hook; echo error >&2\\n' > .git/hooks/pre-commit
        chmod +x .git/hooks/pre-commit");
    let filters = glib::Variant::parse(None, "['modified']").unwrap();
    settings::settings().set_value("vc-status-filters", &filters).unwrap();
    let log = Rc::new(Log {
        folder: top.join("rust").to_str().unwrap().to_owned(),
        text: RefCell::default(),
    });
    let side = Side::open(&log, "true", "");
    side.run();
    side.act("select", &["1"]);
    side.act("activate", &[]);
    side.run();
    assert!(
        log.text.take().contains("meta False bad\u{fffd} <& (repository, working)")
            || settings::settings().boolean("vc-left-is-local")
    );
    let answering = answer(&log);
    let start = Instant::now();
    side.act("action", &["vc-commit"]);
    side.run();
    assert!(start.elapsed() < Duration::from_secs(6), "{:?}", start.elapsed());
    log.text.take();
    side.dump_console();
    let text = log.text.take();
    assert!(text.contains("text error from the hook\\nerror\\n\n"), "{text}");
    assert!(text.contains(" 1 file changed"), "{text}");
    assert_eq!(side.rows().len(), 2, "one of two files was committed");
    answering.remove();

    // Many files
    sh("mkdir many; cd many; seq 5000 | xargs touch");
    side.act("action", &["vc-status-unknown"]);
    side.run();
    assert_eq!(side.rows().len(), 2 + 1 + 5000);
    side.close();
    expect_no_processes();
}

/// Meld searches in the folders above, too: the commands must never run in a repository that has
/// nothing to do with this test.
fn check_place(top: &Path) {
    for folder in top.canonicalize().unwrap().ancestors() {
        for name in [".git", ".hg", ".bzr", ".svn", "CVS", "_darcs"] {
            let path = folder.join(name);
            assert!(path.symlink_metadata().is_err(), "{path:?}: set TMPDIR to another folder");
        }
    }
}

fn main() {
    let dir = env!("CARGO_MANIFEST_DIR");
    let top = std::env::temp_dir().join(format!("meld-vcview-{}", std::process::id()));
    std::fs::create_dir_all(top.join("config")).unwrap();
    check_place(&top);
    let temp_files = top.join("temp");
    std::fs::create_dir(&temp_files).unwrap();
    std::env::set_var("TMPDIR", &temp_files);
    std::env::set_var("XDG_CONFIG_HOME", top.join("config"));
    std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
    for name in ["GIT_AUTHOR_DATE", "GIT_COMMITTER_DATE"] {
        std::env::set_var(name, "2020-01-01T00:00:00Z");
    }
    // Several processes of the original could try to create this at the same time.
    std::fs::create_dir_all(glib::user_data_dir().join("meld")).unwrap();
    common::init();
    oxymeld::register_resources().unwrap();
    style::add_search_path();
    settings::create_settings().unwrap();

    let seeds = std::env::var("MELD_SEEDS").unwrap_or_else(|_| "1-20".to_owned());
    let (first, last) = seeds.split_once('-').unwrap();
    let (first, last): (u32, u32) = (first.parse().unwrap(), last.parse().unwrap());
    let start = |first: u32| -> Child {
        Command::new("python3")
            .args(["-B", &format!("{dir}/tests/vcview.py")])
            .arg(format!("{dir}/../../reference/meld-3.24.1"))
            .args([top.to_str().unwrap(), &first.to_string()])
            .arg((last - first + 1).min(PORTION).to_string())
            .env("XDG_CONFIG_HOME", top.join(format!("config-{first}")))
            .env("TMPDIR", &top)
            .stderr(std::fs::File::create(top.join(format!("python-{first}.log"))).unwrap())
            .stdout(Stdio::null())
            .spawn()
            .unwrap()
    };
    let mut failed = 0;
    let portions = (first..=last).step_by(PORTION as usize);
    let running: Vec<(u32, Child)> = portions.map(|first| (first, start(first))).collect();
    for (first, mut python) in running {
        assert!(python.wait().unwrap().success(), "see {}/python-{first}.log", top.display());
        for seed in first..=last.min(first + PORTION - 1) {
            let folder = top.join(seed.to_string());
            run_case(&folder);
            let read = |name| std::fs::read_to_string(folder.join(name)).unwrap();
            failed += u32::from(!compare(seed, &read("python.txt"), &read("rust.txt")));
            // The others take too long, as they need more time for each command.
            if seed % 3 > 0 {
                failed += u32::from(!interrupt(&folder, seed));
            }
        }
    }
    special_cases(&top.join("special"));
    oxymeld::vcview::delete_temp_files();
    let rest: Vec<_> = std::fs::read_dir(&temp_files).unwrap().map(|f| f.unwrap().path()).collect();
    assert!(rest.is_empty(), "temporary files remain: {rest:?}");
    if failed > 0 {
        println!("{failed} of {} cases differ; see {}", last - first + 1, top.display());
        std::process::exit(1);
    }
    std::fs::remove_dir_all(&top).unwrap();
    println!("{} cases with random repositories and actions are equal", last - first + 1);
}
