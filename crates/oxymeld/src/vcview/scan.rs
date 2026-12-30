// SPDX-FileCopyrightText: 2002-2006 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2010-2019 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/vcview.py` of Meld 3.24.1.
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

//! Finding out what is in a repository, for other threads.  No user interface.

use oxymeld_core::fileops::strerror;
use oxymeld_core::i18n::tr;
use oxymeld_vc::ospath::{abspath, dirname, isdir};
use oxymeld_vc::{get_vcs, Entry, Plugin, State, Vc, VcError};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub type SharedVc = Arc<dyn Vc>;

/// A version control system, as the user can choose it.
pub struct Candidate {
    pub label: String,
    /// None if it cannot be used for the folder
    pub vc: Option<SharedVc>,
}

pub struct Candidates {
    pub list: Vec<Candidate>,
    /// Which one to use
    pub active: usize,
    /// Whether the folder is under version control at all
    pub any_found: bool,
}

/// The folder itself, or the nearest one above it that exists.
///
/// Commands of version control systems run in it, so it must not be a file or a deleted folder.
pub fn existing_folder(path: &OsStr) -> OsString {
    let mut folder = abspath(path);
    while !isdir(&folder) {
        let parent = dirname(&folder);
        if parent.len() >= folder.len() {
            break;
        }
        folder = parent;
    }
    folder
}

/// The systems that can be used for a folder, with `preferred` as the active one if possible.
pub fn find_vcs(folder: &OsStr, preferred: Option<Plugin>) -> Candidates {
    let folder = Path::new(folder);
    let candidate = |(plugin, is_found): (Plugin, bool)| {
        let failed = |text: &str| {
            let label = tr(text).replace("%(name)s", &plugin.name());
            Candidate { label: label.replace("%(cmd)s", plugin.cmd().unwrap_or("")), vc: None }
        };
        if !is_found {
            // Translators: This error message is shown when no repository of this type is found.
            failed("%(name)s (not found)")
        } else if !plugin.is_installed() {
            // Translators: This error message is shown when a version control binary isn't
            // installed.
            failed("%(name)s (%(cmd)s not installed)")
        } else {
            let vc = plugin.valid_repo(folder).then(|| plugin.open(folder).ok()).flatten();
            match vc {
                Some(vc) => Candidate { label: plugin.name(), vc: Some(vc.into()) },
                // Translators: This error message is shown when a version controlled repository
                // is invalid.
                None => failed("%(name)s (invalid repository)"),
            }
        }
    };
    let mut list: Vec<Candidate> = get_vcs(folder).into_iter().map(candidate).collect();
    let find = |f: &dyn Fn(&SharedVc) -> bool| {
        list.iter().position(|candidate| candidate.vc.as_ref().is_some_and(f))
    };
    // Otherwise the innermost repository.  All roots are above the folder.
    let depth = |vc: &SharedVc| vc.root().as_os_str().len();
    let deepest = list.iter().filter_map(|c| c.vc.as_ref()).map(depth).max();
    let active = find(&|vc| Some(vc.plugin()) == preferred)
        .or_else(|| find(&|vc| Some(depth(vc)) == deepest));
    if active.is_none() {
        let vc = Plugin::Null.open(folder).ok().map(SharedVc::from);
        list.insert(0, Candidate { label: Plugin::Null.name(), vc });
    }
    Candidates { list, active: active.unwrap_or(0), any_found: active.is_some() }
}

/// What to tell the user about an error
pub fn error_text(error: &VcError) -> String {
    match error {
        // Without the "(os error 2)" that Rust adds
        VcError::Io(error) => strerror(error),
        error => error.to_string(),
    }
}

pub type EntryFilter = fn(&Entry) -> bool;

/// What to look for in a folder and the folders in it.
pub struct Scan {
    pub vc: SharedVc,
    pub root: PathBuf,
    /// An entry is shown if one of these returns true.
    pub filters: Vec<EntryFilter>,
    /// Whether to show all files in the root folder
    pub is_flat: bool,
}

pub enum Item {
    /// With a number if there will be a [`Folder`] with its contents
    Entry(Entry, Option<usize>),
    Error(String),
}

/// All that is to be shown in the row of a folder.
pub struct Folder {
    /// The number given to the row; 0 is the root.
    pub row: usize,
    pub items: Vec<Item>,
}

pub enum Message {
    /// Reading this folder, relative to the root
    Reading(String),
    Folder(Folder),
}

/// A folder that is to be read, in the order in which this happens: that of the rows, and
/// within a row that of the paths.
type Task = Reverse<(Vec<usize>, PathBuf, usize)>;

impl Scan {
    /// Read all folders, and pass on the results.  Stops when `send` returns false.
    pub fn run(&self, mut send: impl FnMut(Message) -> bool) {
        let mut tasks: BinaryHeap<Task> =
            BinaryHeap::from([Reverse((Vec::new(), self.root.clone(), 0))]);
        let mut rows = 0;
        // With a flat view the folders are complete only at the end.
        let mut flat: BTreeMap<usize, Vec<Item>> = BTreeMap::new();
        while let Some(Reverse((position, path, row))) = tasks.pop() {
            let relative = path.strip_prefix(&self.root).unwrap_or(&path);
            if !send(Message::Reading(relative.to_string_lossy().into_owned())) {
                return;
            }
            let mut items = flat.remove(&row).unwrap_or_default();
            for entry in self.entries(&path, &mut items) {
                let is_shown_folder = entry.isdir && entry.state != State::Ignored;
                if entry.isdir && entry.is_present() {
                    if let Err(error) = entry.path.symlink_metadata() {
                        let name = pyre::repr_str(&entry.path.to_string_lossy());
                        items.push(Item::Error(format!("{name}: {}", strerror(&error))));
                        continue;
                    }
                    if self.is_flat {
                        if is_shown_folder {
                            tasks.push(Reverse((Vec::new(), entry.path.clone(), 0)));
                            // Folders are only shown if they have been changed themselves.
                            if entry.state != State::Normal {
                                items.push(Item::Entry(entry, None));
                            }
                        }
                        continue;
                    }
                }
                let number = is_shown_folder.then(|| {
                    rows += 1;
                    let mut position = position.clone();
                    position.push(items.len());
                    tasks.push(Reverse((position, entry.path.clone(), rows)));
                    rows
                });
                items.push(Item::Entry(entry, number));
            }
            if self.is_flat {
                flat.insert(row, items);
            } else if !send(Message::Folder(Folder { row, items })) {
                return;
            }
        }
        for (row, items) in flat {
            if !send(Message::Folder(Folder { row, items })) {
                return;
            }
        }
    }

    /// The entries to show for a folder: first folders, then files, by name.
    fn entries(&self, folder: &Path, items: &mut Vec<Item>) -> Vec<Entry> {
        let mut entries = self.vc.get_entries(folder).unwrap_or_else(|error| {
            // In the original this ends the scan.
            items.push(Item::Error(format!("{}: {}", folder.display(), error_text(&error))));
            Vec::new()
        });
        entries.retain(|entry| self.filters.iter().any(|filter| filter(entry)));
        entries.sort_unstable_by(|a, b| {
            let key = |e: &Entry| !e.isdir;
            let path = |e: &Entry| e.path.as_os_str().as_bytes().to_owned();
            (key(a), &a.name).cmp(&(key(b), &b.name)).then_with(|| path(a).cmp(&path(b)))
        });
        entries
    }
}
