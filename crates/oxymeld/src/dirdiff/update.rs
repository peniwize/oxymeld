// SPDX-FileCopyrightText: 2002-2006 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2009-2019 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/dirdiff.py` of Meld 3.24.1.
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

//! Showing in the tree what has been found in the folders.

use super::compare::{row_info, Comparer, Item, RowInfo};
use super::scan::{ComparisonOptions, Listing, Message, Problems, Scan};
use super::{set_cursor, DirDiff};
use crate::tree::{DiffTreeStore, Pane, State};
use gtk::glib::{self, markup_escape_text, WeakRef};
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{TreeIter, TreePath, TreeRowReference};
use oxymeld_core::i18n::tr;
use oxymeld_core::task::{pause, Step};
use oxymeld_vc::ospath::{basename, join};
use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// For how long a task may keep the window from reacting.
pub(crate) const SLICE: Duration = Duration::from_millis(10);

/// How many messages of a scan can wait until they are shown.
const MAX_MESSAGES: usize = 64;

/// Replace `{name}` in a translated text.
pub(super) fn fill(text: &str, values: &[(&str, &str)]) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let value = rest.find('}').and_then(|end| {
            let name = &rest[1..end];
            Some((values.iter().find(|(n, _)| *n == name)?.1, end + 1))
        });
        let (value, length) = value.unwrap_or(("{", 1));
        out.push_str(value);
        rest = &rest[length..];
    }
    out + rest
}

/// Receive from another thread, while the window remains responsive.  None if the thread has
/// ended.
pub(crate) async fn receive<T>(
    receiver: &mpsc::Receiver<T>,
    status: &mut Option<String>,
) -> Option<T> {
    loop {
        match receiver.recv_timeout(SLICE) {
            Ok(value) => return Some(value),
            Err(RecvTimeoutError::Disconnected) => return None,
            Err(RecvTimeoutError::Timeout) => {
                pause(status.take().map_or(Step::More, Step::Status)).await;
            }
        }
    }
}

/// Run a function in another thread, while the window remains responsive.
///
/// None if it has panicked, or if there is no other thread.
pub(crate) async fn in_thread<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let (sender, receiver) = mpsc::channel();
    let run = move || {
        // Nobody waits for the result if the task has been stopped.
        let _ = sender.send(f());
    };
    std::thread::Builder::new().name("meld-files".to_owned()).spawn(run).ok()?;
    receive(&receiver, &mut None).await
}

/// Tells the other thread to stop when the task ends, for whatever reason.
struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// A scan that is running or waiting.
///
/// It also ends when the user stops the task.  In the original the folder then remains marked as
/// being scanned, and nothing can be copied any more.
struct RunningScan {
    obj: WeakRef<DirDiff>,
    root: Option<TreeRowReference>,
}

impl Drop for RunningScan {
    fn drop(&mut self) {
        let Some(obj) = self.obj.upgrade() else { return };
        obj.imp().scans.set(obj.imp().scans.get().saturating_sub(1));
        let model = obj.model();
        let path = self.root.as_ref().and_then(|r| r.path());
        if let Some(root) = path.and_then(|path| model.iter(&path)) {
            obj.update_row_state(&root);
        }
    }
}

/// The folders in a folder that are still to be filled, from top to bottom.
struct Frame {
    path: Vec<i32>,
    /// Position of the next folder in the parent
    position: i32,
    folders: std::vec::IntoIter<TreeIter>,
}

/// The state of a scan.  The rows in it remain valid, since only the scan removes rows: anything
/// else that does so stops the scans first.
struct Progress {
    /// The folder that the scan started with, until it is filled
    root: Option<TreeIter>,
    root_path: Vec<i32>,
    frames: Vec<Frame>,
    expanded: BTreeSet<Vec<i32>>,
}

impl Progress {
    /// The next folder to fill.
    fn next(&mut self) -> Option<(TreeIter, Vec<i32>)> {
        if let Some(root) = self.root.take() {
            return Some((root, self.root_path.clone()));
        }
        while let Some(frame) = self.frames.last_mut() {
            if let Some(folder) = frame.folders.next() {
                let mut path = frame.path.clone();
                path.push(frame.position);
                frame.position += 1;
                return Some((folder, path));
            }
            self.frames.pop();
        }
        None
    }

    /// Remove an empty folder, and those above it that are empty then.
    fn prune(&mut self, model: &DiffTreeStore, folder: TreeIter) {
        let mut row = folder;
        while !model.iter_has_child(&row) {
            // The root is always there.
            let Some(parent) = model.iter_parent(&row) else {
                model.add_empty(Some(&row), EMPTY);
                return;
            };
            model.remove(&row);
            if let Some(frame) = self.frames.last_mut() {
                frame.position -= 1;
            }
            if !model.iter_has_child(&parent) {
                self.frames.pop();
            }
            row = parent;
        }
    }
}

const EMPTY: &str = "empty folder";

/// The way in which a row shows its files.
fn show(panes: &mut [Pane], info: &RowInfo) {
    let is_any_dir = info.files.iter().flatten().any(|f| f.is_dir);
    for (pane, file) in panes.iter_mut().zip(&info.files) {
        let Some(file) = file else {
            pane.set_state(State::NonExist, is_any_dir, None);
            pane.is_newest = false;
            pane.set_missing_details();
            continue;
        };
        let link = file.link_target.as_ref().map(|target| {
            let name = pane.path.as_deref().map(basename).unwrap_or_default();
            let escape = |text: &OsStr| markup_escape_text(&text.to_string_lossy());
            format!("{} ⟶ {}", escape(&name), escape(target))
        });
        pane.set_state(info.state, file.is_dir, link.as_deref());
        if link.is_some() {
            pane.icon = Some("symbolic-link-symbolic");
        }
        pane.is_newest = file.is_newest;
        pane.size = i64::try_from(file.size).unwrap_or(i64::MAX);
        pane.time = file.mtime;
        pane.mode = file.mode as i32;
    }
}

/// The files of a row, for finding out its state.
pub(super) fn items(paths: Vec<Option<OsString>>) -> Vec<Item> {
    let item = |path: Option<OsString>| Item { path: path.unwrap_or_default(), known: None };
    paths.into_iter().map(item).collect()
}

impl DirDiff {
    pub(super) fn comparer(&self) -> Comparer {
        let filters = self.imp().text_filters.borrow();
        Comparer {
            shallow: self.shallow_comparison(),
            time_resolution_ns: self.time_resolution(),
            apply_text_filters: self.apply_text_filters(),
            ignore_blank_lines: self.ignore_blank_lines(),
            regexes: filters
                .iter()
                .filter(|f| f.active)
                .filter_map(|f| f.byte_filter.clone())
                .collect(),
        }
    }

    /// Update a row at once.  Only for folders, as files may take long to compare.
    pub(super) fn update_row_state(&self, row: &TreeIter) {
        let model = self.model();
        let items = items(model.value_paths(row));
        if let Some(info) = row_info(&items, &self.comparer(), &AtomicBool::new(false)) {
            model.update(row, |panes| show(panes, &info));
        }
    }

    /// Update rows after comparing their files again in another thread.
    pub(super) async fn update_rows(this: &WeakRef<Self>, rows: Vec<TreeRowReference>) {
        for reference in rows {
            let Some(obj) = this.upgrade() else { return };
            let path = |r: &TreeRowReference| r.path();
            let model = obj.model();
            let Some(row) = path(&reference).and_then(|p| model.iter(&p)) else { continue };
            let (items, comparer) = (items(model.value_paths(&row)), obj.comparer());
            drop((obj, model));
            let cancelled = CancelOnDrop(Arc::default());
            let flag = cancelled.0.clone();
            let info = in_thread(move || row_info(&items, &comparer, &flag)).await.flatten();
            // The tree can be another one now.
            let Some(obj) = this.upgrade() else { return };
            let model = obj.model();
            let row = path(&reference).and_then(|p| model.iter(&p));
            if let (Some(row), Some(info)) = (row, info) {
                model.update(&row, |panes| show(panes, &info));
            }
        }
        if let Some(obj) = this.upgrade() {
            // The original forgets both after copying and deleting, so that the next change to go
            // to can be a wrong row.
            obj.imp().force_cursor_recalculate.set(true);
            obj.update_action_sensitivity();
        }
    }

    pub(super) fn update_rows_later(&self, rows: &[TreePath]) {
        let model = self.model();
        let rows = rows.iter().filter_map(|path| TreeRowReference::new(&model, path)).collect();
        let this = self.downgrade();
        self.imp().base.scheduler.add_coroutine(async move {
            Self::update_rows(&this, rows).await;
        });
    }

    fn mark_in_progress_row(&self, row: &TreeIter) {
        self.model().update(row, |panes| {
            for pane in panes {
                let name = pane.path.as_deref().map(basename).unwrap_or_default();
                let name = markup_escape_text(&name.to_string_lossy());
                pane.set_state(State::Spinner, true, Some(&format!("{name} (scanning…)")));
                pane.is_newest = false;
                pane.set_missing_details();
            }
        });
    }

    /// Whether the tree is changing, so that nothing should be copied or deleted.
    pub(super) fn is_busy(&self) -> bool {
        self.imp().scans.get() > 0 || self.is_copying()
    }

    /// Fill the tree from `row` on.
    pub(super) fn recursively_update(&self, row: &TreeIter) {
        let model = self.model();
        while let Some(child) = model.iter_children(Some(row)) {
            model.remove(&child);
        }
        let imp = self.imp();
        imp.scans.set(imp.scans.get() + 1);
        self.mark_in_progress_row(row);
        let root = model.path(row).and_then(|path| TreeRowReference::new(&model, &path));
        let scan = RunningScan { obj: self.downgrade(), root };
        imp.base.scheduler.add_coroutine(Self::fill_tree(scan));
    }

    fn new_scan(&self, roots: Vec<OsString>) -> Scan {
        let imp = self.imp();
        let option = |name| imp.base.action_state(name) == Some(true);
        let filters = imp.name_filters.borrow();
        Scan {
            roots,
            options: ComparisonOptions {
                ignore_case: option("folder-ignore-case"),
                normalise_encoding: option("folder-normalize-encoding"),
            },
            comparer: self.comparer(),
            name_filters: filters
                .iter()
                .filter(|f| f.active)
                .filter_map(|f| f.filter.clone())
                .collect(),
            states: imp.state_filters.borrow().clone(),
            ignore_symlinks: self.ignore_symlinks(),
        }
    }

    async fn fill_tree(running: RunningScan) {
        let this = running.obj.clone();
        // Copying can remove rows.  (Normally another task keeps this one from running then, but
        // that can be stopped.)
        while this.upgrade().is_some_and(|obj| obj.is_copying()) {
            pause(Step::More).await;
        }
        let (label, scan, mut progress) = {
            let Some(obj) = this.upgrade() else { return };
            for view in obj.views() {
                view.selection().unselect_all();
            }
            let model = obj.model();
            let path = running.root.as_ref().and_then(|r| r.path());
            let Some(path) = path else { return };
            let Some(root) = model.iter(&path) else { return };
            let roots = model.value_paths(&root).into_iter().map(Option::unwrap_or_default);
            let progress = Progress {
                root: Some(root),
                root_path: path.indices(),
                frames: Vec::new(),
                expanded: BTreeSet::new(),
            };
            let label = obj.imp().label_text.borrow().clone();
            (label, obj.new_scan(roots.collect()), progress)
        };
        let scanning = tr("[{label}] Scanning {folder}");
        let status = |folder: &str| fill(&scanning, &[("label", &label), ("folder", folder)]);
        pause(Step::Status(status(""))).await;

        let (sender, receiver) = mpsc::sync_channel(MAX_MESSAGES);
        let cancelled = CancelOnDrop(Arc::default());
        let flag = cancelled.0.clone();
        let run = move || scan.run(&flag, |message| sender.send(message).is_ok());
        if std::thread::Builder::new().name("meld-scan".to_owned()).spawn(run).is_err() {
            glib::g_critical!("oxymeld", "Cannot start a thread");
            return;
        }

        let mut started = Instant::now();
        let mut new_status = None;
        let problems = loop {
            let Some(message) = receive(&receiver, &mut new_status).await else {
                glib::g_critical!("oxymeld", "The scan has failed");
                return;
            };
            match message {
                Message::Folder(name) => new_status = Some(status(&name)),
                Message::Skipped => {
                    progress.next();
                }
                Message::Listing(listing) => {
                    let Some((folder, path)) = progress.next() else { return };
                    let rows = Self::insert_rows(&this, &folder, &listing, &mut started).await;
                    let Some(rows) = rows else { return };
                    let Some(obj) = this.upgrade() else { return };
                    obj.folder_filled(&mut progress, folder, path, &listing, rows);
                }
                Message::Done(problems) => break problems,
            }
            if started.elapsed() > SLICE {
                pause(new_status.take().map_or(Step::More, Step::Status)).await;
                started = Instant::now();
            }
        };

        {
            let Some(obj) = this.upgrade() else { return };
            let is_everything = progress.root_path == [0];
            obj.show_result(problems, is_everything && progress.expanded.is_empty());
            obj.views()[0].expand_to_path(&TreePath::new_first());
        }
        for path in &progress.expanded {
            let Some(obj) = this.upgrade() else { return };
            obj.views()[0].expand_to_path(&TreePath::from_indicesv(path));
            drop(obj);
            if started.elapsed() > SLICE {
                pause(Step::More).await;
                started = Instant::now();
            }
        }
        pause(Step::Status(fill(&tr("[{label}] Done"), &[("label", &label)]))).await;

        // Updates the state of the row.
        drop(running);
        let Some(obj) = this.upgrade() else { return };
        obj.imp().force_cursor_recalculate.set(true);
        let root = TreePath::from_indicesv(&progress.root_path);
        let model = obj.model();
        // It is another row if the folder has been removed because there is nothing to show.
        if model.iter(&root).is_some_and(|row| model.value_path(&row, 0).is_some()) {
            set_cursor(&obj.views()[0], &root);
        }
    }

    /// Show the contents of a folder.  Returns the rows of the folders in it.
    ///
    /// The rows are inserted from the last to the first one, always at the start of the folder:
    /// the time that GTK needs to insert a row depends on its position.
    async fn insert_rows(
        this: &WeakRef<Self>,
        folder: &TreeIter,
        listing: &Listing,
        started: &mut Instant,
    ) -> Option<Vec<TreeIter>> {
        let mut folders = Vec::with_capacity(listing.folders);
        for (i, row) in listing.rows.iter().enumerate().rev() {
            let mut panes: Vec<Pane> = row.paths.iter().map(|p| Pane::for_path(p)).collect();
            show(&mut panes, &row.info);
            let iter = this.upgrade()?.model().insert_row(Some(folder), Some(0), panes);
            if i < listing.folders {
                folders.push(iter);
            }
            if started.elapsed() > SLICE {
                pause(Step::More).await;
                *started = Instant::now();
            }
        }
        let model = this.upgrade()?.model();
        for (pane, message) in listing.errors.iter().rev() {
            model.insert_row(Some(folder), Some(0), model.error_row(message, *pane));
        }
        folders.reverse();
        Some(folders)
    }

    /// Decide what to do with a folder after its rows have been inserted.
    fn folder_filled(
        &self,
        progress: &mut Progress,
        folder: TreeIter,
        path: Vec<i32>,
        listing: &Listing,
        folders: Vec<TreeIter>,
    ) {
        let model = self.model();
        if listing.is_different {
            progress.expanded.insert(path.clone());
        }
        if !listing.rows.is_empty() {
            let position = listing.errors.len() as i32;
            progress.frames.push(Frame { path, position, folders: folders.into_iter() });
        } else if self.imp().state_filters.borrow().contains(&State::Normal) || !listing.is_complete
        {
            // The folder is empty, or nothing in it is to be shown.
            model.add_empty(Some(&folder), EMPTY);
            if model.iter_parent(&folder).is_none() {
                progress.expanded.insert(progress.root_path.clone());
            }
        } else {
            progress.prune(&model, folder);
        }
    }

    /// Tell the user about problems, or that there are no differences.
    fn show_result(&self, problems: Problems, is_identical: bool) {
        let Problems { invalid, shadowed, whitespace, duplicate } = &problems;
        if !(invalid.is_empty() && shadowed.is_empty() && whitespace.is_empty()) {
            self.show_tree_wide_errors(&problems);
        } else if let Some(folder) = duplicate {
            self.show_duplicate_folder(folder);
        } else if is_identical {
            self.show_identical_status();
        }
    }

    fn show_duplicate_folder(&self, folder: &OsStr) {
        let areas = &self.widgets().msgarea_mgr;
        let name = markup_escape_text(&folder.to_string_lossy());
        let text = tr("Folder {} is being compared to itself").replacen("{}", &name, 1);
        for area in &areas[..self.num_panes()] {
            area.add_dismissable_msg("dialog-warning-symbolic", &text, "", areas);
        }
    }

    fn show_identical_status(&self) {
        let is_shallow = self.shallow_comparison();
        let mut secondary = vec![if is_shallow {
            tr("Scanned files in folders appear identical, but contents have not been scanned.")
        } else {
            tr("Contents of scanned files in folders are identical.")
        }];
        if self.imp().name_filters.borrow().iter().any(|f| f.active) {
            secondary.push(tr("File filters are in use, so not all files have been scanned."));
        }
        if !is_shallow && self.imp().text_filters.borrow().iter().any(|f| f.active) {
            secondary.push(tr("Text filters are in use and may be masking content differences."));
        }
        let secondary = secondary.join(" ");
        for (pane, area) in self.widgets().msgarea_mgr[..self.num_panes()].iter().enumerate() {
            let primary = tr("Folders have no differences");
            let message = area.new_from_text_and_icon(&primary, Some(&secondary), None);
            // Only one of the buttons can have the mnemonic.
            let label = if pane == 0 { tr("Hi_de") } else { tr("Hide") };
            message.add_button(&label, gtk::ResponseType::Close);
            let weak = self.downgrade();
            message.connect_response(move |_, _| {
                if let Some(obj) = weak.upgrade() {
                    obj.widgets().msgarea_mgr.iter().for_each(|area| area.clear());
                }
            });
            message.show_all();
        }
    }

    fn show_tree_wide_errors(&self, problems: &Problems) {
        let panes = self.num_panes();
        // The original does not escape the names, so that nothing is shown if there is a "&" or
        // "<" in them.
        let file = |folder: &OsStr, name: &str| {
            let path = join(folder, OsStr::new(name));
            markup_escape_text(&path.to_string_lossy()).to_string()
        };
        let mut texts = vec![[const { Vec::new() }; 3]; panes];
        for (pane, folder, name) in &problems.invalid {
            texts[*pane][0].push(file(folder, name));
        }
        for (pane, folder, name, hiding) in &problems.shadowed {
            let (first, second) = (file(folder, name), file(folder, hiding));
            texts[*pane][1].push(fill(
                &tr("“{first_file}” hidden by “{second_file}”"),
                &[("first_file", &first), ("second_file", &second)],
            ));
        }
        for (_, folder, name) in &problems.whitespace {
            for texts in &mut texts {
                texts[2].push(file(folder, name));
            }
        }
        let kinds = [
            (
                tr("Files with invalid encodings found"),
                tr("Some files were in an incorrect encoding. The names are something like:"),
            ),
            (
                tr("Files hidden by case insensitive comparison"),
                tr("You are running a case insensitive comparison on a case sensitive \
                    filesystem. The following files in this folder are hidden:"),
            ),
            (
                tr("Files had mismatched leading or trailing whitespace"),
                tr("This comparison found some files that differed only in leading or trailing \
                    whitespace. Their names appear as:"),
            ),
        ];
        for (area, texts) in self.widgets().msgarea_mgr.iter().zip(texts) {
            let found: Vec<_> = kinds.iter().zip(&texts).filter(|(_, t)| !t.is_empty()).collect();
            // The original uses the header for one kind also for the following panes.
            let header = match found[..] {
                [] => continue,
                [((header, _), _)] => header.clone(),
                _ => tr("Multiple errors occurred while scanning this folder"),
            };
            let messages: Vec<_> = found
                .iter()
                .map(|((_, introduction), names)| format!("{introduction}\n{}", names.join("\n")))
                .collect();
            area.add_dismissable_msg("dialog-error-symbolic", &header, &messages.join("\n\n"), &[]);
        }
    }
}
