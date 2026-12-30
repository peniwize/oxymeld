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

//! The versions of a file with which it is compared.

use crate::melddoc::{DiffOptions, Meta};
use gtk::gio;
use oxymeld_core::i18n::tr;
use oxymeld_vc::ospath::basename;
use oxymeld_vc::{Conflict, State, Vc, VcError};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// Files that are to be deleted when the program ends
static TEMP_FILES: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

fn temp_files() -> MutexGuard<'static, Vec<PathBuf>> {
    TEMP_FILES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Delete the temporary files.  To be called when the program ends.
pub fn delete_temp_files() {
    for file in temp_files().drain(..) {
        let _ = std::fs::remove_file(file);
    }
}

/// The order of the panes, as the user has chosen it.
#[derive(Clone, Copy)]
pub(super) struct Order {
    /// Whether the file is to the left of the version in the repository
    pub left_is_local: bool,
    /// Whether in a conflict the local version is at the left
    pub local_merge_remote: bool,
}

/// The files to compare, from left to right.
pub(super) struct Versions {
    pub files: Vec<PathBuf>,
    /// Whether these are the three sides of a conflict
    pub is_conflict: bool,
}

/// Get the versions of a file from the repository.  This can take long.
pub(super) fn get_versions(vc: &dyn Vc, path: &Path, order: Order) -> Result<Versions, VcError> {
    if vc.get_entry(path).state == State::Conflict {
        let sides = match order.local_merge_remote {
            true => [Conflict::THIS, Conflict::Merged, Conflict::OTHER],
            false => [Conflict::OTHER, Conflict::Merged, Conflict::THIS],
        };
        let mut files = Vec::new();
        let mut result = Ok(());
        for side in sides {
            match vc.get_path_for_conflict(path, side) {
                Ok((file, is_temporary)) => {
                    if is_temporary {
                        protect(&file);
                    }
                    files.push(file);
                }
                Err(error) => {
                    result = Err(error);
                    break;
                }
            }
        }
        match result {
            Ok(()) => return Ok(Versions { files, is_conflict: true }),
            // Darcs.  In the original such files cannot be opened.
            Err(VcError::NotImplemented) => {}
            Err(error) => return Err(error),
        }
    }
    let committed = vc.get_path_for_repo_file(path, None)?;
    protect(&committed);
    let files = match order.left_is_local {
        true => vec![path.to_owned(), committed],
        false => vec![committed, path.to_owned()],
    };
    Ok(Versions { files, is_conflict: false })
}

/// Let nobody edit a temporary file, and delete it at the end.
fn protect(file: &Path) {
    let _ = std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o444));
    temp_files().push(file.to_owned());
}

impl Versions {
    /// The labels etc. for the comparison of the file `path`.
    pub fn options(&self, view: &super::VcView, path: &Path, order: Order) -> DiffOptions {
        let name = basename(path.as_os_str()).to_string_lossy().into_owned();
        let text = |text: &str| Some(tr(text).replacen("%s", &name, 1));
        let (labels, tablabel) = if self.is_conflict {
            let (local, remote) = (text("%s — local"), text("%s — remote"));
            match order.local_merge_remote {
                true => (vec![local, None, remote], text("%s (local, merge, remote)")),
                false => (vec![remote, None, local], text("%s (remote, merge, local)")),
            }
        } else {
            let committed = text("%s — repository");
            match order.left_is_local {
                true => (vec![None, committed], text("%s (working, repository)")),
                false => (vec![committed, None], text("%s (repository, working)")),
            }
        };
        DiffOptions {
            auto_compare: false,
            auto_merge: false,
            merge_output: self.is_conflict.then(|| gio::File::for_path(path)),
            meta: Some(Meta {
                parent: self.is_conflict.then(|| view.clone()),
                prompt_resolve: self.is_conflict,
                tablabel,
                labels,
            }),
        }
    }
}
