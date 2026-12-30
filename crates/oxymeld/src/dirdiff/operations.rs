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

//! Copying and deleting.

use super::scan::text_for_filter;
use super::update::{fill, in_thread};
use super::DirDiff;
use crate::iohelpers::trash_or_confirm;
use crate::misc::{ask, guard, question, show_error, CANCEL};
use crate::tree::TreeRow;
use adw::ResponseAppearance;
use gtk::gio;
use gtk::glib::{self, markup_escape_text, WeakRef};
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use oxymeld_core::fileops::{self, CopyError};
use oxymeld_core::i18n::tr;
use oxymeld_core::platform::{bytes, error_text};
use oxymeld_core::task::Step;
use oxymeld_vc::ospath::{basename, dirname, exists, isdir, isfile};
use pyre::repr_str;
use std::ffi::{OsStr, OsString};
use std::path::Path;

/// A file or folder that is to be copied.
struct Copy {
    row: TreeRow,
    src: OsString,
    dst: OsString,
}

/// Python's `repr` for a path, which has a surrogate for each byte that is not valid UTF-8.
fn repr_path(path: &OsString) -> String {
    let mut invalid = bytes(path).utf8_chunks().flat_map(|chunk| {
        let real = chunk.valid().chars().filter(|&c| c == char::REPLACEMENT_CHARACTER);
        real.map(|_| None).chain(chunk.invalid().iter().map(|&b| Some(b)))
    });
    let mut out = String::new();
    for c in repr_str(&text_for_filter(path)).chars() {
        match (c, if c == char::REPLACEMENT_CHARACTER { invalid.next().flatten() } else { None }) {
            (_, Some(byte)) => out += &format!("\\udc{byte:02x}"),
            (c, None) => out.push(c),
        }
    }
    out
}

/// Python's text for an error.
fn describe(error: &CopyError) -> String {
    let name = repr_path;
    match error {
        CopyError::System(code, paths) => {
            let names: Vec<_> = paths.iter().map(name).collect();
            let text = error_text(*code);
            format!("[Errno {code}] {text}: {}", names.join(" -> "))
        }
        CopyError::NotAFile => "Not a file".to_owned(),
        CopyError::SameFile(src, dst) => {
            format!("{} and {} are the same file", name(src), name(dst))
        }
        CopyError::NamedPipe(path) => format!("`{}` is a named pipe", path.to_string_lossy()),
    }
}

fn copy_file(src: &OsStr, dst: &OsStr) -> Result<(), CopyError> {
    let folder = dirname(dst);
    if !exists(&folder) {
        fileops::make_dirs(Path::new(&folder))?;
    }
    fileops::copy2(Path::new(src), Path::new(&folder))
}

/// Ask whether to copy a folder over another one.
async fn may_replace(folder: &OsStr, doc: &WeakRef<DirDiff>) -> bool {
    let name = basename(folder).to_string_lossy().into_owned();
    // Escaped, unlike in the original, where names with "&" or "<" made this text vanish.
    let parent = markup_escape_text(&dirname(folder).to_string_lossy()).to_string();
    let secondary = tr("Another folder with the same name already exists in “%s”.\n\
        If you replace the existing folder, all files in it will be lost.");
    let (cancel, replace) = (tr("_Cancel"), tr("_Replace"));
    let dialog = question(
        &tr("Replace folder “%s”?").replacen("%s", &name, 1),
        &secondary.replacen("%s", &parent, 1),
        &[
            (CANCEL, &cancel, ResponseAppearance::Default),
            ("replace", &replace, ResponseAppearance::Destructive),
        ],
    );
    ask(dialog, doc.upgrade().as_ref()).await == "replace"
}

async fn show_copy_error(doc: &WeakRef<DirDiff>, copy: &Copy, error: &str) {
    let escape = |text: &OsStr| markup_escape_text(&text.to_string_lossy()).to_string();
    let text = tr("Couldn’t copy {source}\nto {dest}.\n\n{error}");
    let values = [
        ("source", &*escape(&copy.src)),
        ("dest", &*escape(&copy.dst)),
        ("error", &*markup_escape_text(error)),
    ];
    let text = fill(&text, &values);
    show_error(doc.upgrade().as_ref(), &tr("Error copying file"), &text).await;
}

impl DirDiff {
    pub(super) fn is_copying(&self) -> bool {
        self.imp().operations.tasks_pending()
    }

    /// Copy the selected files and folders to the pane at the left (-1) or right (1).
    pub(super) fn copy_selected(&self, direction: isize) {
        let Some((pane, rows)) = self.selected() else { return };
        let target = pane.checked_add_signed(direction).filter(|&p| p < self.num_panes());
        let Some(target) = target.filter(|_| !self.is_busy()) else { return };
        // From bottom to top, so that the files in a folder come before the folder.
        let copies: Vec<Copy> = rows
            .into_iter()
            .rev()
            .filter_map(|row| Some(Copy { src: row.path(pane)?, dst: row.path(target)?, row }))
            .collect();
        if copies.is_empty() {
            return;
        }

        let this = self.downgrade();
        self.imp().operations.add_coroutine(async move {
            for copy in copies {
                Self::copy(&this, copy).await;
            }
        });
        self.run_operations();
    }

    async fn copy(this: &WeakRef<Self>, copy: Copy) {
        let (src, dst) = (copy.src.clone(), copy.dst.clone());
        let is_folder = isdir(&src);
        let result = if isfile(&src) {
            in_thread(move || copy_file(&src, &dst)).await
        } else if is_folder {
            if exists(&dst) && !may_replace(&dst, this).await {
                return;
            }
            in_thread(move || fileops::copytree(Path::new(&src), Path::new(&dst))).await
        } else {
            return;
        };
        let error = match &result {
            Some(Ok(())) => None,
            Some(Err(error)) => Some(describe(error)),
            None => Some("The thread for copying has failed".to_owned()),
        };

        let Some(obj) = this.upgrade() else { return };
        if is_folder {
            // The original does not do this after an error, although files may have been copied.
            if copy.row.is_in_tree() {
                obj.recursively_update(&copy.row);
            }
        } else if error.is_none() {
            // Also the folders above, which may have been created
            let rows = std::iter::successors(Some(copy.row.clone()), TreeRow::parent);
            let rows: Vec<_> = rows.filter(|row| !row.is_root()).collect();
            drop(obj);
            Self::update_rows(this, rows).await;
        }
        if let Some(error) = error {
            show_copy_error(this, &copy, &error).await;
        }
    }

    /// Run the tasks in `operations`, and show that something is being done.
    ///
    /// They are not tasks of the document's scheduler, because these can be stopped at any time.
    fn run_operations(&self) {
        let imp = self.imp();
        if imp.operation_source.borrow().is_some() {
            return;
        }
        let this = self.downgrade();
        let source = glib::idle_add_local(move || {
            let Some(obj) = this.upgrade() else { return glib::ControlFlow::Break };
            let imp = obj.imp();
            imp.operations.iteration();
            if imp.operations.tasks_pending() {
                return glib::ControlFlow::Continue;
            }
            imp.operation_source.replace(None);
            guard(|| obj.operations_done());
            glib::ControlFlow::Break
        });
        imp.operation_source.replace(Some(source));

        // Shows the spinner, and keeps scans from starting until everything is copied.
        let this = self.downgrade();
        imp.base.scheduler.add_task(move || match this.upgrade() {
            Some(obj) if obj.is_copying() => Step::More,
            _ => Step::Done,
        });
        self.update_action_sensitivity();
    }

    fn operations_done(&self) {
        let imp = self.imp();
        if imp.close_later.take() {
            self.close();
            return;
        }
        if imp.refresh_later.take() {
            self.set_locations();
        }
        self.update_action_sensitivity();
    }

    /// Move the selected files and folders to the trash, or delete them.
    pub(super) async fn delete_selected(this: WeakRef<Self>) {
        let Some(obj) = this.upgrade().filter(|obj| !obj.is_busy()) else { return };
        let Some((pane, rows)) = obj.selected() else { return };
        // All files are found out before, since the selection changes.
        let files: Vec<(TreeRow, OsString)> = rows
            .into_iter()
            .rev()
            .filter_map(|row| Some((row.path(pane).filter(|f| !f.is_empty())?, row)))
            .map(|(file, row)| (row, file))
            .collect();
        obj.imp().is_deleting.set(true);
        obj.update_action_sensitivity();
        drop(obj);
        for (row, path) in files {
            let file = gio::File::for_path(&path);
            let result = trash_or_confirm(&file, this.upgrade().as_ref()).await;
            let Some(obj) = this.upgrade() else { return };
            match result {
                Ok(true) => obj.file_deleted(&row),
                Ok(false) => {}
                Err(error) => {
                    // The original escapes the name for markup, but this text is not markup.
                    let title = tr("Error deleting {}").replacen("{}", &file.parse_name(), 1);
                    show_error(Some(&obj), &title, &markup_escape_text(&error)).await;
                }
            }
        }
        if let Some(obj) = this.upgrade() {
            obj.imp().is_deleting.set(false);
            obj.update_action_sensitivity();
        }
    }

    fn file_deleted(&self, row: &TreeRow) {
        if !row.is_in_tree() {
            return;
        }
        // Is it still there in another pane?
        if row.paths().into_iter().flatten().any(|file| exists(&file)) {
            self.update_rows_later(vec![row.clone()]);
        } else {
            self.remove_row(row);
            self.recalculate_cursor();
            self.update_action_sensitivity();
        }
    }
}
