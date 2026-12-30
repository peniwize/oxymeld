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

use gtk::prelude::*;
use gtk::{gio, glib, ResponseType, TreeIter, TreePath};
use oxymeld::melddoc::{DiffRequest, MeldDocExt};
use oxymeld::treehelpers::next_sibling;
use oxymeld::ui::vcdialogs::CommitDialog;
use oxymeld::vcview::VcView;
use oxymeld::{settings, style, tree::DiffTreeStore};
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

fn boolean(value: bool) -> &'static str {
    if value {
        "True"
    } else {
        "False"
    }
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
    let (log, count) = (log.clone(), Cell::new(0));
    glib::timeout_add_local(Duration::from_millis(10), move || {
        for window in gtk::Window::list_toplevels() {
            let Ok(dialog) = window.downcast::<gtk::Dialog>() else { continue };
            if !dialog.is_visible() {
                continue;
            }
            count.set(count.get() + 1);
            let count = count.get();
            if let Some(dialog) = dialog.downcast_ref::<gtk::MessageDialog>() {
                let mut secondary = show(dialog.secondary_text());
                // The original escapes the wrong one of the two texts.
                for (entity, char) in [
                    ("&lt;", "<"),
                    ("&gt;", ">"),
                    ("&quot;", "\""),
                    ("&apos;", "'"),
                    ("&amp;", "&"),
                ] {
                    secondary = secondary.replace(entity, char);
                }
                log.print(format!("dialog {} | {secondary}", show(dialog.text())));
            } else {
                assert!(dialog.is::<CommitDialog>());
                for label in all::<gtk::Label>(&dialog) {
                    log.print(format!("label {}", label.text()));
                }
                let combo = all::<gtk::ComboBox>(&dialog).remove(0);
                let model = combo.model().unwrap();
                let rows = std::iter::successors(model.iter_first(), |r| next_sibling(&model, r));
                let rows: Vec<_> = rows
                    .map(|row| {
                        let text = |column| model.value(&row, column).get::<String>().unwrap();
                        format!("({}, {})", pyre::repr_str(&text(0)), pyre::repr_str(&text(1)))
                    })
                    .collect();
                let active = combo.active().map_or(-1, |i| i as i32);
                log.print(format!("history [{}] {active}", rows.join(", ")));
                let view = all::<gtk::TextView>(&dialog).remove(0);
                let buffer = view.buffer().unwrap();
                let text = || buffer.property::<String>("text");
                log.print(format!("prefill {} {}", text(), buffer.cursor_position()));
                log.print(format!(
                    "view {} {} {} {}",
                    boolean(view.property("show-right-margin")),
                    view.property::<u32>("right-margin-position"),
                    view.pango_context().font_description().unwrap().to_str(),
                    boolean(view.is_focus()),
                ));
                if count % 5 == 4 && !rows.is_empty() {
                    combo.set_active(Some((count % rows.len()) as u32));
                } else if text().is_empty() || count % 2 == 1 {
                    buffer.set_text(MESSAGES[count % MESSAGES.len()]);
                }
                log.print(format!("message {}", text()));
            }
            let cancel = count % 5 == 2;
            dialog.response(if cancel { ResponseType::Cancel } else { ResponseType::Ok });
            break;
        }
        glib::ControlFlow::Continue
    })
}

struct Side {
    log: Rc<Log>,
    window: gtk::Window,
    doc: VcView,
    view: gtk::TreeView,
    console: gtk::TextView,
    systems: gtk::ComboBox,
    status: String,
    /// The last conflict that was opened
    conflict: Rc<RefCell<Option<PathBuf>>>,
}

fn find<W: IsA<gtk::Widget>>(doc: &VcView, name: &str) -> W {
    fn visit(widget: &gtk::Widget, name: &str, out: &mut Option<gtk::Widget>) {
        if widget.buildable_name().is_some_and(|n| n == name) {
            *out = Some(widget.clone());
        } else if let Some(container) = widget.downcast_ref::<gtk::Container>() {
            container.forall(|w| visit(w, name, out));
        }
    }
    let mut out = None;
    visit(doc.upcast_ref(), name, &mut out);
    out.unwrap().downcast().unwrap()
}

impl Side {
    fn open(log: &Rc<Log>, status: &str, place: &str) -> Side {
        let window = gtk::Window::new(gtk::WindowType::Toplevel);
        window.set_default_size(900, 600);
        let doc = VcView::new();
        window.add(&doc);
        window.show();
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
            view: find(&doc, "treeview"),
            console: find(&doc, "consoleview"),
            systems: find(&doc, "combobox_vcs"),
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
            while gtk::events_pending() {
                gtk::main_iteration();
            }
            if !scheduler.tasks_pending() {
                return;
            }
            let start = Instant::now();
            scheduler.iteration();
            let time = start.elapsed();
            assert!(time < Duration::from_millis(500), "the program was blocked for {time:?}");
        }
    }

    fn visible_rows(&self) -> Vec<TreePath> {
        let mut rows = Vec::new();
        self.visit(&mut |path, _| {
            let mut parent = path.clone();
            let mut is_visible = true;
            while is_visible && parent.up() && parent.depth() > 0 {
                is_visible = self.view.row_expanded(&parent);
            }
            if is_visible {
                rows.push(path.clone());
            }
        });
        rows
    }

    fn visit(&self, f: &mut impl FnMut(&TreePath, &TreeIter)) {
        fn visit(
            model: &DiffTreeStore,
            row: Option<TreeIter>,
            f: &mut impl FnMut(&TreePath, &TreeIter),
        ) {
            for row in std::iter::successors(row, |row| next_sibling(model, row)) {
                f(&model.path(&row).unwrap(), &row);
                visit(model, model.iter_children(Some(&row)), f);
            }
        }
        let model = self.doc.model();
        visit(model, model.iter_first(), f);
    }

    fn act(&self, op: &str, args: &[&str]) {
        let imp = self.doc.implementation();
        let base = imp.base().unwrap();
        let model = self.doc.model();
        match op {
            "select" => {
                let rows = self.visible_rows();
                self.view.grab_focus();
                self.view.selection().unselect_all();
                let chosen = args.iter().map(|i| &rows[i.parse::<usize>().unwrap() % rows.len()]);
                let none = None::<&gtk::TreeViewColumn>;
                TreeViewExt::set_cursor(&self.view, chosen.clone().next().unwrap(), none, false);
                chosen.for_each(|path| self.view.selection().select_path(path));
            }
            "action" => base.view_action_group.activate_action(args[0], None),
            "location" => {
                let place = format!("{}/work{}", self.log.folder, args.join(" "));
                self.doc.set_location(Some(Path::new(&place)));
            }
            "touch" => {
                for path in self.view.selection().selected_rows().0 {
                    let path = model.value_path(&model.iter(&path).unwrap(), 0);
                    let Some(file) = path.map(PathBuf::from) else { continue };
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
                if let Some(path) = TreeViewExt::cursor(&self.view).0 {
                    self.view.row_activated(&path, &self.view.column(0).unwrap());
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
                let list = self.systems.model().unwrap();
                let rows = std::iter::successors(list.iter_first(), |r| next_sibling(&list, r));
                let usable: Vec<u32> = (0..)
                    .zip(rows)
                    .filter(|(_, row)| list.value(row, 2).get::<bool>().unwrap())
                    .map(|(i, _)| i)
                    .collect();
                // None if this has been stopped before it was known
                let Some(active) = self.systems.active() else { return };
                let active = usable.iter().position(|i| *i == active).unwrap();
                self.systems.set_active(Some(usable[(active + 1) % usable.len()]));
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
        let mut line = format!("cursor {} selected", show(TreeViewExt::cursor(&self.view).0));
        for path in self.view.selection().selected_rows().0 {
            let _ = write!(line, " {path}");
        }
        line += " expanded";
        self.view.map_expanded_rows(|_, path| {
            let _ = write!(line, " {path}");
        });
        print(line);
        for file in imp.comparison().unwrap().1 {
            print(format!("comparison {}", file.unwrap().path().unwrap().display()));
        }
        let filters = settings::settings().strv("vc-status-filters");
        print(format!("filters {}", filters.join(Some(" "))).trim_end().to_owned());
        let label: oxymeld::ui::pathlabel::PathLabel = find(&self.doc, "filelabel");
        let file = label.gfile().unwrap().path().unwrap();
        let custom = label.property::<Option<String>>("custom-label");
        print(format!("name {} {}", file.display(), custom.unwrap_or_default()));

        let list = self.systems.model().unwrap();
        let active = self.systems.active().unwrap();
        let mut line = format!("systems {active} {}", show(self.systems.tooltip_text()));
        for row in std::iter::successors(list.iter_first(), |row| next_sibling(&list, row)) {
            let is_usable = boolean(list.value(&row, 2).get().unwrap());
            let _ = write!(line, " {}={is_usable}", list.value(&row, 0).get::<String>().unwrap());
        }
        print(line);

        let model = self.doc.model();
        self.visit(&mut |path, row| {
            let file = model.value_path(row, 0).map(|p| p.to_str().unwrap().to_owned());
            let state = show(model.state(row, 0).map(|s| s as i32));
            print(format!("row {path} {} {state} {}", show(file), cells(&self.view, model, row)));
        });
        let console: gtk::Widget = find(&self.doc, "console_vbox");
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
        let buffer = self.console.buffer().unwrap();
        let mut start = buffer.start_iter();
        while !start.is_end() {
            let mut end = start;
            end.forward_to_tag_toggle(None::<&gtk::TextTag>);
            let tags = start.tags().into_iter().map(|tag| show(tag.name()));
            let text = buffer.text(&start, &end, true).unwrap();
            self.log.print(format!("text {} {text}", tags.collect::<Vec<_>>().join(" ")));
            start = end;
        }
        buffer.set_text("");
    }

    /// Close the view, which must be freed then.
    fn close(self) {
        self.doc.implementation().on_delete_event();
        let weak = self.doc.downgrade();
        unsafe { self.window.destroy() };
        drop(self);
        while gtk::events_pending() {
            gtk::main_iteration();
        }
        assert!(weak.upgrade().is_none(), "the document is still there");
    }
}

/// All that the cells of a row show.
fn cells(view: &gtk::TreeView, model: &DiffTreeStore, row: &TreeIter) -> String {
    let mut out = Vec::new();
    for (i, column) in view.columns().iter().enumerate() {
        TreeViewColumnExt::cell_set_cell_data(column, model, row, false, false);
        for cell in CellLayoutExt::cells(column) {
            if cell.has_property("icon-name", None) {
                out.push(show(cell.property::<Option<String>>("icon-name")));
                out.push(cell.property::<Option<String>>("emblem-name").unwrap_or_default());
                out.push(rgba(cell.property("icon-tint")));
                continue;
            }
            if i == 0 {
                let is_set: bool = cell.property("foreground-set");
                out.push(rgba(cell.property::<Option<_>>("foreground-rgba").filter(|_| is_set)));
                let style: gtk::pango::Style = cell.property("style");
                out.push((glib::translate::IntoGlib::into_glib(style)).to_string());
                out.push(cell.property::<i32>("weight").to_string());
                out.push((cell.property::<bool>("strikethrough") as i32).to_string());
            }
            out.push(cell.property::<Option<String>>("text").unwrap_or_default());
        }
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
            if gtk::events_pending() {
                gtk::main_iteration();
            }
            if scheduler.tasks_pending() {
                scheduler.iteration();
            }
        }
    }
    side.run();
    // Another system may be active.
    while side.systems.active() != Some(0) && random(50) > 0 {
        side.act("system", &[]);
        side.run();
    }
    side.act("action", &["refresh"]);
    side.run();
    side.act("select", &["0"]);
    side.run();
    side.console.buffer().unwrap().set_text("");
    log.text.borrow_mut().clear();
    side.dump();
    let actual = log.text.take();
    let other = Side::open(&log, status, "");
    other.run();
    if other.systems.active() != side.systems.active() {
        other.systems.set_active(side.systems.active());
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
        gtk::main_iteration_do(false);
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
    let mut rows = 0;
    side.visit(&mut |_, _| rows += 1);
    assert_eq!(rows, 2, "one of two files was committed");
    answering.remove();

    // Many files
    sh("mkdir many; cd many; seq 5000 | xargs touch");
    side.act("action", &["vc-status-unknown"]);
    side.run();
    side.visit(&mut |_, _| rows += 1);
    assert_eq!(rows, 2 + 2 + 1 + 5000);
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
