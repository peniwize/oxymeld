// SPDX-FileCopyrightText: The Meld authors
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/iohelpers.py` of Meld 3.24.1.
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

//! File dialogs, trash and short names of files; a port of `meld/iohelpers.py`.

use crate::misc::{ask, question, CANCEL};
use crate::window::is_directory;
use adw::ResponseAppearance;
use gtk::gio::prelude::FileExt as _;
use gtk::prelude::*;
use gtk::{gio, glib};
use oxymeld_core::i18n::tr;
use oxymeld_core::platform::is_in_memory;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

const NONE: Option<&gio::Cancellable> = None;

/// Move a file or folder to the trash, without asking.  If that is not possible, ask the user
/// whether to delete it permanently.  Returns whether it is gone.
pub async fn trash_or_confirm(
    file: &gio::File,
    parent: Option<&impl IsA<gtk::Widget>>,
) -> Result<bool, String> {
    if let Err(error) = file.trash(NONE) {
        // Not supported: the file is on a mount point (probably of a network), not another
        // problem.  Failed: this is what NFS mounts give.
        let expected = [gio::IOErrorEnum::NotSupported, gio::IOErrorEnum::Failed];
        if !expected.iter().any(|&e| error.matches(e)) {
            return Err(error.message().to_string());
        }
    } else {
        return Ok(true);
    }
    match file.query_file_type(gio::FileQueryInfoFlags::NONE, NONE) {
        gio::FileType::Directory => return Err(tr("Deleting remote folders is not supported")),
        gio::FileType::Regular => {}
        _ => return Err(tr("Not a file or directory")),
    }
    let heading = tr("“{}” can’t be put in the trash. Do you want to delete it immediately?");
    let (cancel, delete) = (tr("_Cancel"), tr("_Delete Permanently"));
    let dialog = question(
        &heading.replacen("{}", &file.parse_name(), 1),
        &tr("This remote location does not support sending items to the trash."),
        &[
            (CANCEL, &cancel, ResponseAppearance::Default),
            ("delete", &delete, ResponseAppearance::Destructive),
        ],
    );
    if ask(dialog, parent).await != "delete" {
        return Ok(false);
    }
    file.delete(NONE).map(|()| true).map_err(|e| e.message().to_string())
}

/// Ask for the name of a file to save to.  The dialog asks before replacing an existing file.
pub async fn prompt_save_filename(
    title: &str,
    parent: &impl IsA<gtk::Widget>,
) -> Result<Option<gio::File>, glib::Error> {
    let dialog = gtk::FileDialog::builder().title(title).build();
    let window = parent.root().and_downcast::<gtk::Window>();
    chosen(dialog.save_future(window.as_ref()).await)
}

/// Ask for a file or folder to open.  An error is reported, and None is returned.
///
/// `initial` is the file or folder that is selected first, or the folder that contains the files.
pub async fn choose(
    title: &str,
    is_folder: bool,
    initial: Option<&gio::File>,
    parent: &impl IsA<gtk::Widget>,
) -> Option<gio::File> {
    let dialog = gtk::FileDialog::builder().title(title).build();
    match initial {
        Some(folder) if is_folder || is_directory(folder) => {
            dialog.set_initial_folder(Some(folder));
        }
        file => dialog.set_initial_file(file),
    }
    let window = parent.root().and_downcast::<gtk::Window>();
    let result = if is_folder {
        dialog.select_folder_future(window.as_ref()).await
    } else {
        dialog.open_future(window.as_ref()).await
    };
    chosen(result).unwrap_or_else(|error| {
        glib::g_critical!("oxymeld", "Cannot choose a file: {error}");
        None
    })
}

/// The result of a file dialog; None if the user has cancelled it.
pub fn chosen<T>(result: Result<T, glib::Error>) -> Result<Option<T>, glib::Error> {
    match result {
        Err(e) if e.matches(gtk::DialogError::Dismissed) => Ok(None),
        Err(e) if e.matches(gtk::DialogError::Cancelled) => Ok(None),
        result => result.map(Some),
    }
}

/// The deepest folder that contains all files.
pub fn find_shared_parent_path(files: &[Option<gio::File>]) -> Option<gio::File> {
    let files: Vec<&gio::File> = files.iter().map(Option::as_ref).collect::<Option<_>>()?;
    let mut parent = files.first()?.parent();
    if files.len() == 1 {
        return parent;
    }
    while let Some(folder) = parent {
        if files.iter().all(|f| folder.relative_path(*f).is_some()) {
            return Some(folder);
        }
        parent = folder.parent();
    }
    None
}

fn display(path: &Path) -> String {
    glib::filename_display_name(path).to_string()
}

/// The path of a file, with "~" for the home directory.
pub fn format_home_relative_path(file: &gio::File) -> String {
    match gio::File::for_path(glib::home_dir()).relative_path(file) {
        Some(relative) => display(&Path::new("~").join(relative)),
        None => file.parse_name().to_string(),
    }
}

/// Shorten the path of a file that is displayed next to others with the same `parent`.
///
/// What is left is the first folder below the parent, which is where the paths differ, and the
/// last one, with "…" in place of folders left out.  If the last one has a short name, such as
/// `src`, the one before it is shown too.
pub fn format_parent_relative_path(
    parent: &gio::File,
    descendant: &gio::File,
) -> Result<String, String> {
    let folder = descendant
        .parent()
        .ok_or_else(|| format!("Path {} has no parent", descendant.parse_name()))?;
    let relative = parent.relative_path(&folder).unwrap_or_default();
    let parts: Vec<&OsStr> = relative.iter().collect();

    let mut base = parts.first().map(PathBuf::from);
    let mut last: Vec<&OsStr> = parts.iter().skip(1).last().copied().into_iter().collect();
    if parts.len() > 2 && last[0].to_string_lossy().chars().count() < 5 {
        last.insert(0, parts[parts.len() - 2]);
    }
    let has_elided_path = parts.len() > last.len() + 1;

    let show_parent = !parent.has_parent(None::<&gio::File>);
    // A single component looks odd, so without a base the parent is shown.
    if !show_parent && base.is_none() {
        base = parent.basename();
    }
    let ellipsis = |shown: bool| shown.then(|| PathBuf::from("…"));
    let path: PathBuf = [ellipsis(!show_parent), base, ellipsis(has_elided_path)]
        .into_iter()
        .flatten()
        .chain(last.into_iter().map(PathBuf::from))
        .chain(descendant.basename())
        .collect();
    let start = if show_parent { format_home_relative_path(parent) } else { String::new() };
    Ok(start + &display(&path))
}

/// Whether a file is in a file system that is kept in memory, where files are not watched.
pub fn is_file_on_tmpfs(file: &gio::File) -> bool {
    file.path().is_some_and(|path| is_in_memory(&path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_parents() {
        let cases: [(&[Option<&str>], Option<&str>); 9] = [
            (&[], None),
            (&[Some("/foo/a/b/c")], Some("/foo/a/b")),
            (&[Some("/foo/a"), Some("/foo/b")], Some("/foo")),
            (&[Some("/foo/a"), Some("/foo/b"), Some("/foo/c")], Some("/foo")),
            (&[Some("/foo/a/asd/asd"), Some("/foo/b")], Some("/foo")),
            (&[Some("/foo/a/"), Some("/foo/b/asd/asd")], Some("/foo")),
            (&[Some("/foo/a/"), Some("/bar/b/")], Some("/")),
            (&[Some("/foo/a"), None], None),
            (&[Some("/foo/a"), None, Some("/foo/c")], None),
        ];
        for (paths, expected) in cases {
            let files: Vec<_> = paths.iter().map(|p| p.map(gio::File::for_path)).collect();
            let parent = find_shared_parent_path(&files).and_then(|f| f.path());
            assert_eq!(parent.as_deref(), expected.map(Path::new), "{paths:?}");
        }
    }

    #[test]
    fn labels_below_a_parent() {
        let cases = [
            ("/home/hey/", "/home/hey/foo.txt", "…/hey/foo.txt"),
            ("/", "/foo.txt", "/foo.txt"),
            ("/", "/a/b/foo.txt", "/a/b/foo.txt"),
            ("/home/hey/", "/home/hey/project/foo.txt", "…/project/foo.txt"),
            ("/home/hey/", "/home/hey/project/package/foo.txt", "…/project/package/foo.txt"),
            (
                "/home/hey/",
                "/home/hey/project/package/subpackage/foo.txt",
                "…/project/…/subpackage/foo.txt",
            ),
            (
                "/home/hey/",
                "/home/hey/project/package/src/foo.txt",
                "…/project/package/src/foo.txt",
            ),
        ];
        for (parent, child, expected) in cases {
            let [parent, child] = [parent, child].map(gio::File::for_path);
            let expected = expected.replace('/', std::path::MAIN_SEPARATOR_STR);
            assert_eq!(format_parent_relative_path(&parent, &child), Ok(expected));
        }
        let root = gio::File::for_path("/");
        assert!(format_parent_relative_path(&root, &root).is_err());
    }
}
