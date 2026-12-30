// SPDX-FileCopyrightText: 2002-2006 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2009 Vincent Legoll <vincent.legoll@gmail.com>
// SPDX-FileCopyrightText: 2012-2013 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2001 Python Software Foundation
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later AND Python-2.0.1
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/misc.py` of Meld 3.24.1 and `shutil` of Python.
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
//
// The texts of the other licences, which apply to the parts taken over, are in the folder LICENSES.

//! Copying files and folders; the parts of `meld/misc.py` for that, and what they use of Python's
//! `shutil`.

use crate::platform::{self, error_codes, error_text};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

/// Why something could not be copied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CopyError {
    /// The error number of the system, and the file or files that it is about
    System(i32, Vec<OsString>),
    /// Neither a file nor a folder nor a link
    NotAFile,
    SameFile(OsString, OsString),
    NamedPipe(OsString),
}

type Result<T> = std::result::Result<T, CopyError>;

/// The message for an error, in the language of the user and without its number.
pub fn strerror(error: &io::Error) -> String {
    match error.raw_os_error() {
        Some(code) => error_text(code),
        None => error.to_string(),
    }
}

/// Make an error of the system one about `path`.
fn about(path: &Path) -> impl Fn(io::Error) -> CopyError + '_ {
    |error| system(&error, &[path])
}

fn system(error: &io::Error, paths: &[&Path]) -> CopyError {
    let code = error.raw_os_error().unwrap_or(error_codes::INPUT_OUTPUT);
    CopyError::System(code, paths.iter().map(|p| p.as_os_str().to_owned()).collect())
}

/// Create a folder and those above it that are missing.
pub fn make_dirs(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty() && !p.exists()) {
        match make_dirs(parent) {
            // Somebody else has just created it.
            Err(CopyError::System(error_codes::EXISTS, _)) => {}
            result => result?,
        }
    }
    fs::create_dir(path).map_err(about(path))
}

fn make_link(target: &Path, link: &Path) -> Result<()> {
    platform::make_link(target, link).map_err(|e| system(&e, &[target, link]))
}

/// Copy the contents of a file, replacing what is in `dst`.
fn copy_contents(src: &Path, dst: &Path) -> Result<()> {
    let from = fs::metadata(src);
    let to = fs::metadata(dst);
    if let (Ok(from), Ok(to)) = (&from, &to) {
        let ids = (platform::file_id(src, from), platform::file_id(dst, to));
        if matches!(ids, (Ok(from), Ok(to)) if from == to) {
            return Err(CopyError::SameFile(src.into(), dst.into()));
        }
    }
    for (path, metadata) in [(src, &from), (dst, &to)] {
        // Opening one would wait for another program.
        if metadata.as_ref().is_ok_and(platform::is_fifo) {
            return Err(CopyError::NamedPipe(path.into()));
        }
    }
    let mut source = File::open(src).map_err(about(src))?;
    let mut target = File::create(dst).map_err(about(dst))?;
    let both = |e: io::Error| system(&e, &[src, dst]);
    io::copy(&mut source, &mut target).map_err(both)?;
    platform::close(target).map_err(both)
}

/// Python's `shutil.copystat`
fn copy_metadata(src: &Path, dst: &Path) -> Result<()> {
    platform::copy_metadata(src, dst).map_err(|(error, path)| system(&error, &[&path]))
}

/// Ignore the given errors: some file systems, such as NTFS, have no permissions etc.
fn unless(result: Result<()>, ignored: &[i32]) -> Result<()> {
    match result {
        Err(CopyError::System(code, _)) if ignored.contains(&code) => Ok(()),
        result => result,
    }
}

/// Copy a file with its times and permissions.  Links are copied as links.
///
/// If `dst` is a folder, then the copy is put there.
pub fn copy2(src: &Path, dst: &Path) -> Result<()> {
    let dst: PathBuf = match (dst.is_dir(), src.file_name()) {
        (true, Some(name)) => dst.join(name),
        _ => dst.to_owned(),
    };
    if !src.is_file() {
        return Err(CopyError::NotAFile);
    }
    if src.is_symlink() {
        let target = fs::read_link(src).map_err(about(src))?;
        if dst.symlink_metadata().is_ok() {
            fs::remove_file(&dst).map_err(about(&dst))?;
        }
        // The original then copies time and permissions of the file that the link points to.
        // This changes a file that was not to be touched, or fails if there is no such file.
        return make_link(&target, &dst);
    }
    copy_contents(src, &dst)?;
    unless(copy_metadata(src, &dst), &[error_codes::NOT_PERMITTED, error_codes::NOT_SUPPORTED])
}

/// Whether `path` is somewhere in `folder`.
fn is_inside(path: &Path, folder: &Path) -> bool {
    let id = |p: &Path| fs::metadata(p).ok().and_then(|m| platform::file_id(p, &m).ok());
    let folder = id(folder);
    path.ancestors().skip(1).any(|p| {
        let p = if p.as_os_str().is_empty() { Path::new(".") } else { p };
        folder.is_some() && id(p) == folder
    })
}

/// Copy a folder with everything in it.  Links are copied as links.
///
/// If `dst` exists, then files in it that are also in `src` are replaced, and others are kept.
pub fn copytree(src: &Path, dst: &Path) -> Result<()> {
    // The original would never come to an end.
    if !src.is_symlink() && is_inside(dst, src) {
        return Err(CopyError::System(error_codes::INVALID, vec![src.into(), dst.into()]));
    }
    copy_folder(src, dst)
}

fn copy_folder(src: &Path, dst: &Path) -> Result<()> {
    if src.is_symlink() {
        let target = fs::read_link(src).map_err(about(src))?;
        // The original fails if there is already such a link.
        if fs::read_link(dst).is_ok_and(|old| old == target) {
            return Ok(());
        }
        return make_link(&target, dst);
    }
    unless(fs::create_dir(dst).map_err(about(dst)), &[error_codes::EXISTS])?;
    let entries: io::Result<Vec<OsString>> =
        fs::read_dir(src).and_then(|dir| dir.map(|entry| Ok(entry?.file_name())).collect());
    for name in entries.map_err(about(src))? {
        let (src, dst) = (src.join(&name), dst.join(&name));
        if src.is_symlink() || src.is_dir() {
            copy_folder(&src, &dst)?;
        } else {
            copy2(&src, &dst)?;
        }
    }
    unless(copy_metadata(src, dst), &[error_codes::NOT_PERMITTED])
}
