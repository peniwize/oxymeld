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

//! Reading the folders in another thread; the part of `_search_recursively_iter` of
//! `meld/dirdiff.py` that does not need the user interface.

use super::compare::{row_info, Comparer, Item, Known, RowInfo};
use gtk::glib;
use oxymeld_core::fileops::strerror;
use oxymeld_core::platform::{bytes, error_codes, file_id, FileId};
use oxymeld_vc::ospath::join;
use oxymeld_vc::State;
use pyre::Regex;
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug, Default)]
pub struct ComparisonOptions {
    pub ignore_case: bool,
    pub normalise_encoding: bool,
}

/// The files of a folder in all panes, with matching ones brought together.
pub struct CanonicalListing<T> {
    panes: usize,
    options: ComparisonOptions,
    items: HashMap<String, Vec<Option<(String, T)>>>,
    stripped: HashMap<String, String>,
    /// Pane, name, and the name by which it is hidden
    pub errors: Vec<(usize, String, String)>,
    /// Names that differ from others only in white space around them
    pub whitespace: Vec<(usize, String)>,
}

/// Python's `str.strip`.
pub fn strip(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_whitespace() || ('\x1c'..='\x1f').contains(&c))
}

/// What names have in common that are to be matched with each other.
pub fn canonical_name(name: &str, options: ComparisonOptions) -> String {
    let mut key = name.to_owned();
    if options.ignore_case {
        key = key.to_lowercase();
    }
    if options.normalise_encoding && !key.is_ascii() {
        // Composed or decomposed does not matter, as this is only for matching.
        key = glib::normalize(&key, glib::NormalizeMode::DefaultCompose).into();
    }
    key
}

impl<T> CanonicalListing<T> {
    pub fn new(panes: usize, options: ComparisonOptions) -> Self {
        CanonicalListing {
            panes,
            options,
            items: HashMap::new(),
            stripped: HashMap::new(),
            errors: Vec::new(),
            whitespace: Vec::new(),
        }
    }

    pub fn add(&mut self, pane: usize, name: &str, data: T) {
        let key = canonical_name(name, self.options);
        let stripped = strip(&key);
        match self.stripped.get(stripped) {
            Some(other) if *other != key => self.whitespace.push((pane, name.to_owned())),
            Some(_) => {}
            None => {
                self.stripped.insert(stripped.to_owned(), key.clone());
            }
        }
        let panes = self.panes;
        let row = self.items.entry(key).or_insert_with(|| (0..panes).map(|_| None).collect());
        match &row[pane] {
            Some((hiding, _)) => self.errors.push((pane, name.to_owned(), hiding.clone())),
            None => row[pane] = Some((name.to_owned(), data)),
        }
    }

    /// The sorted rows.  Where a file is missing, its name is that of the first one present.
    pub fn into_rows(self) -> Vec<Vec<(String, Option<T>)>> {
        let fill = |row: Vec<Option<(String, T)>>| {
            let name = row.iter().flatten().next().map(|f| f.0.clone()).unwrap_or_default();
            let fill = |file| match file {
                Some((name, data)) => (name, Some(data)),
                None => (name.clone(), None),
            };
            row.into_iter().map(fill).collect::<Vec<_>>()
        };
        let mut rows: Vec<_> = self.items.into_values().map(fill).collect();
        rows.sort_by(|a, b| a.iter().map(|f| &f.0).cmp(b.iter().map(|f| &f.0)));
        rows
    }
}

/// What to do in a scan.
pub struct Scan {
    /// The folder to start with, in each pane
    pub roots: Vec<OsString>,
    pub options: ComparisonOptions,
    pub comparer: Comparer,
    /// The active filters for names; what they match is left out.
    pub name_filters: Vec<Regex>,
    /// What to show
    pub states: Vec<State>,
    pub ignore_symlinks: bool,
}

pub struct Row {
    pub paths: Vec<OsString>,
    pub info: RowInfo,
}

/// The contents of a folder.
pub struct Listing {
    /// Messages to show in place of files: pane, text
    pub errors: Vec<(usize, String)>,
    /// First the folders, each of which will be listed later, then the files
    pub rows: Vec<Row>,
    pub folders: usize,
    pub is_different: bool,
    /// Whether the folder exists in all panes
    pub is_complete: bool,
}

/// Names that need a warning: pane, folder, name.
#[derive(Default)]
pub struct Problems {
    pub invalid: Vec<(usize, OsString, String)>,
    /// With the name of the file that hides this one
    pub shadowed: Vec<(usize, OsString, String, String)>,
    pub whitespace: Vec<(usize, OsString, String)>,
    /// A folder that is compared to itself
    pub duplicate: Option<OsString>,
}

/// Each folder gives `Folder` and `Listing`, or only `Skipped`, in the order in which they are in
/// the tree.  The last message is `Done`.
pub enum Message {
    /// The folder that is going to be read, relative to the first one
    Folder(String),
    Listing(Listing),
    /// Not a folder in any pane
    Skipped,
    Done(Problems),
}

/// How Python shows names that are not valid UTF-8: with the bytes of the surrogates that it
/// uses for them.
fn printable(name: &OsStr) -> String {
    let mut out = String::new();
    for chunk in bytes(name).utf8_chunks() {
        out.push_str(chunk.valid());
        for &byte in chunk.invalid() {
            let code = 0xDC00 + u32::from(byte);
            out += &format!("\\xed\\x{:02x}\\x{:02x}", 0x80 | code >> 6 & 0x3f, 0x80 | code & 0x3f);
        }
    }
    out
}

/// One character for each byte that is not valid, as Python has it when matching a filter.
pub(super) fn text_for_filter(name: &OsStr) -> String {
    let mut out = String::new();
    for chunk in bytes(name).utf8_chunks() {
        out.push_str(chunk.valid());
        out.extend(chunk.invalid().iter().map(|_| char::REPLACEMENT_CHARACTER));
    }
    out
}

/// The entries of a folder in the order of the file system.
fn list(folder: &OsStr) -> io::Result<Vec<OsString>> {
    std::fs::read_dir(folder)?.map(|entry| Ok(entry?.file_name())).collect()
}

struct Scanner<'a> {
    scan: Scan,
    followed: HashSet<FileId>,
    problems: Problems,
    cancelled: &'a AtomicBool,
}

/// The scan has been cancelled.
struct Cancelled;

impl Scan {
    /// Scan all folders.  `send` returns whether to go on.
    pub fn run(self, cancelled: &AtomicBool, mut send: impl FnMut(Message) -> bool) {
        let prefix = self.roots.first().map_or(0, |r| r.len()) + 1;
        let mut todo = vec![self.roots.clone()];
        let mut scanner = Scanner {
            scan: self,
            followed: HashSet::new(),
            problems: Problems::default(),
            cancelled,
        };
        let mut last = Vec::new();
        while let Some(folders) = todo.pop() {
            let exists: Vec<bool> = folders.iter().map(|f| oxymeld_vc::ospath::isdir(f)).collect();
            if !exists.contains(&true) {
                last = folders;
                if !send(Message::Skipped) {
                    return;
                }
                continue;
            }
            let relative = bytes(&folders[0]).get(prefix..).unwrap_or_default();
            if !send(Message::Folder(String::from_utf8_lossy(relative).into_owned())) {
                return;
            }
            let Ok(listing) = scanner.list_folder(&folders, &exists) else { return };
            let subfolders = &listing.rows[..listing.folders];
            todo.extend(subfolders.iter().rev().map(|r| r.paths.clone()));
            last = folders;
            if !send(Message::Listing(listing)) {
                return;
            }
        }
        let mut names = last.iter();
        while let Some(folder) = names.next() {
            if names.clone().any(|f| f == folder) {
                scanner.problems.duplicate = Some(folder.clone());
            }
        }
        send(Message::Done(scanner.problems));
    }
}

impl Scanner<'_> {
    fn list_folder(&mut self, folders: &[OsString], exists: &[bool]) -> Result<Listing, Cancelled> {
        let mut dirs = CanonicalListing::new(folders.len(), self.scan.options);
        let mut files = CanonicalListing::new(folders.len(), self.scan.options);
        let mut errors = Vec::new();
        let mut is_different = false;
        let mut invalid = Vec::new();

        for (pane, folder) in folders.iter().enumerate().filter(|(pane, _)| exists[*pane]) {
            let entries = match list(folder) {
                Ok(entries) => entries,
                Err(error) => {
                    errors.push((pane, strerror(&error)));
                    is_different = true;
                    continue;
                }
            };
            for entry in entries {
                if self.cancelled.load(Ordering::Relaxed) {
                    return Err(Cancelled);
                }
                let matches =
                    |text: &str| self.scan.name_filters.iter().any(|f| f.is_match_at_start(text));
                let Some(name) = entry.to_str() else {
                    if !matches(&text_for_filter(&entry)) {
                        invalid.push((pane, folder.clone(), printable(&entry)));
                    }
                    continue;
                };
                if matches(name) {
                    continue;
                }
                let path = join(folder, &entry);
                let metadata = match std::fs::symlink_metadata(&path) {
                    Ok(metadata) => metadata,
                    Err(error) => {
                        errors.push((pane, format!("{name}{}", strerror(&error))));
                        continue;
                    }
                };
                let is_link = metadata.is_symlink();
                let metadata = if !is_link {
                    metadata
                } else {
                    let is_new = |id| self.followed.insert(id);
                    if self.scan.ignore_symlinks
                        || !file_id(std::path::Path::new(&path), &metadata).is_ok_and(is_new)
                    {
                        continue;
                    }
                    match std::fs::metadata(&path) {
                        Ok(target) => target,
                        Err(error) => {
                            let reason = match error.raw_os_error() {
                                Some(error_codes::NOT_FOUND) => ": Dangling symlink".to_owned(),
                                _ => strerror(&error),
                            };
                            errors.push((pane, format!("{name}{reason}")));
                            is_different = true;
                            continue;
                        }
                    }
                };
                let known = Known { stat: (&metadata).into(), is_link };
                if metadata.is_file() {
                    files.add(pane, name, known);
                } else if metadata.is_dir() {
                    dirs.add(pane, name, known);
                }
            }
        }

        self.problems.invalid.extend(invalid);
        for listing in [&mut dirs, &mut files] {
            for (pane, name, hiding) in listing.errors.drain(..) {
                self.problems.shadowed.push((pane, folders[pane].clone(), name, hiding));
            }
            for (pane, name) in listing.whitespace.drain(..) {
                self.problems.whitespace.push((pane, folders[pane].clone(), name));
            }
        }
        let mut rows = self.rows(folders, dirs)?;
        let folder_count = rows.len();
        rows.extend(self.rows(folders, files)?);
        is_different |= rows.iter().any(|row| row.info.is_different());
        Ok(Listing {
            errors,
            rows,
            folders: folder_count,
            is_different,
            is_complete: !exists.contains(&false),
        })
    }

    /// The rows that have a state that is to be shown.
    fn rows(
        &self,
        folders: &[OsString],
        listing: CanonicalListing<Known>,
    ) -> Result<Vec<Row>, Cancelled> {
        let mut rows = Vec::new();
        for names in listing.into_rows() {
            let items: Vec<Item> = folders
                .iter()
                .zip(names)
                .map(|(folder, (name, known))| Item { path: join(folder, name.as_ref()), known })
                .collect();
            let info = row_info(&items, &self.scan.comparer, self.cancelled).ok_or(Cancelled)?;
            // Folders are kept, except those that are only in one pane.  If they turn out to
            // have nothing to show, then they are removed later.
            let present: Vec<_> = info.files.iter().flatten().collect();
            let is_common = info.files.len() == present.len() || present.len() > 1;
            let is_common_folder = is_common && present.iter().all(|f| f.is_dir);
            let is_shown = info.filter_states.iter().any(|s| self.scan.states.contains(s));
            if is_shown || is_common_folder {
                rows.push(Row { paths: items.into_iter().map(|i| i.path).collect(), info });
            }
        }
        Ok(rows)
    }
}
