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
use crate::misc::{error_dialog, modal_dialog, Buttons};
use crate::template::guard;
use gtk::gio::prelude::FileExt as _;
use gtk::glib::{self, markup_escape_text, WeakRef};
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gio, MessageType, ResponseType, TreeRowReference};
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
    row: TreeRowReference,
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
fn may_replace(folder: &OsStr) -> bool {
    let name = basename(folder).to_string_lossy().into_owned();
    // Escaped, unlike in the original, where names with "&" or "<" made this text vanish.
    let parent = markup_escape_text(&dirname(folder).to_string_lossy()).to_string();
    let secondary = tr("Another folder with the same name already exists in “%s”.\n\
        If you replace the existing folder, all files in it will be lost.");
    let response = modal_dialog(
        &tr("Replace folder “%s”?").replacen("%s", &name, 1),
        &secondary.replacen("%s", &parent, 1),
        Buttons::Custom(&[
            (&tr("_Cancel"), ResponseType::Cancel, None),
            (&tr("_Replace"), ResponseType::Ok, Some("destructive-action")),
        ]),
        None,
        MessageType::Warning,
    );
    response == ResponseType::Ok
}

fn show_copy_error(copy: &Copy, error: &str) {
    let escape = |text: &OsStr| markup_escape_text(&text.to_string_lossy()).to_string();
    let text = tr("Couldn’t copy {source}\nto {dest}.\n\n{error}");
    let values = [
        ("source", &*escape(&copy.src)),
        ("dest", &*escape(&copy.dst)),
        ("error", &*markup_escape_text(error)),
    ];
    error_dialog(&tr("Error copying file"), &fill(&text, &values));
}

impl DirDiff {
    pub(super) fn is_copying(&self) -> bool {
        self.imp().operations.tasks_pending()
    }

    /// Copy the selected files and folders to the pane at the left (-1) or right (1).
    pub(super) fn copy_selected(&self, direction: isize) {
        let Some((pane, paths)) = self.selected() else { return };
        let target = pane.checked_add_signed(direction).filter(|&p| p < self.num_panes());
        let Some(target) = target.filter(|_| !self.is_busy()) else { return };
        let model = self.model();
        // From bottom to top, so that the files in a folder come before the folder.
        let copies: Vec<Copy> = paths
            .iter()
            .rev()
            .filter_map(|path| {
                let row = model.iter(path)?;
                Some(Copy {
                    row: TreeRowReference::new(&model, path)?,
                    src: model.value_path(&row, pane)?,
                    dst: model.value_path(&row, target)?,
                })
            })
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
            if exists(&dst) && !may_replace(&dst) {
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
        let model = obj.model();
        let path = copy.row.path();
        if is_folder {
            // The original does not do this after an error, although files may have been copied.
            if let Some(row) = path.and_then(|path| model.iter(&path)) {
                obj.recursively_update(&row);
            }
        } else if error.is_none() {
            // Also the folders above, which may have been created
            let row = path.and_then(|path| model.iter(&path));
            let rows = std::iter::successors(row, |row| model.iter_parent(row));
            let rows: Vec<_> = rows
                .filter(|row| model.iter_parent(row).is_some())
                .filter_map(|row| TreeRowReference::new(&model, &model.path(&row)?))
                .collect();
            drop((obj, model));
            Self::update_rows(this, rows).await;
        }
        if let Some(error) = error {
            show_copy_error(&copy, &error);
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
            self.on_close_request();
            return;
        }
        if imp.refresh_later.take() {
            self.set_locations();
        }
        self.update_action_sensitivity();
    }

    /// Move the selected files and folders to the trash, or delete them.
    pub(super) fn delete_selected(&self) {
        if self.is_busy() {
            return;
        }
        let Some((pane, paths)) = self.selected() else { return };
        let model = self.model();
        // All files are found out before, since the tree can change while a dialog is shown.  In
        // the original the paths of rows could then belong to other files.
        let files: Vec<(TreeRowReference, OsString)> = paths
            .iter()
            .rev()
            .filter_map(|path| {
                let file = model.value_path(&model.iter(path)?, pane).filter(|f| !f.is_empty())?;
                Some((TreeRowReference::new(&model, path)?, file))
            })
            .collect();
        for (row, path) in files {
            let file = gio::File::for_path(&path);
            match trash_or_confirm(&file) {
                Ok(true) => self.file_deleted(&row),
                Ok(false) => {}
                Err(error) => {
                    // The original escapes the name for markup, but this text is not markup.
                    let title = tr("Error deleting {}").replacen("{}", &file.parse_name(), 1);
                    error_dialog(&title, &markup_escape_text(&error));
                }
            }
        }
    }

    fn file_deleted(&self, row: &TreeRowReference) {
        let model = self.model();
        self.imp().force_cursor_recalculate.set(true);
        let Some(path) = row.path() else { return };
        let Some(row) = model.iter(&path) else { return };
        // Is it still there in another pane?
        if model.value_paths(&row).into_iter().flatten().any(|file| exists(&file)) {
            self.update_rows_later(&[path]);
        } else {
            model.remove(&row);
            self.update_action_sensitivity();
        }
    }

    fn on_close_request(&self) {
        use crate::melddoc::DocImpl;
        self.imp().on_delete_event();
    }
}
