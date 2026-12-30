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

use std::ffi::{CStr, CString, OsString};
use std::fs::{self, File};
use std::io;
use std::os::fd::IntoRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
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
        Some(code) => errno_text(code),
        None => error.to_string(),
    }
}

pub fn errno_text(code: i32) -> String {
    let mut buffer = [0; 256];
    // SAFETY: the buffer is valid, and always terminated by strerror_r.
    unsafe {
        libc::strerror_r(code, buffer.as_mut_ptr(), buffer.len());
        CStr::from_ptr(buffer.as_ptr()).to_string_lossy().into_owned()
    }
}

/// Make an error of the system one about `path`.
fn about(path: &Path) -> impl Fn(io::Error) -> CopyError + '_ {
    |error| system(&error, &[path])
}

fn system(error: &io::Error, paths: &[&Path]) -> CopyError {
    let code = error.raw_os_error().unwrap_or(libc::EIO);
    CopyError::System(code, paths.iter().map(|p| p.as_os_str().to_owned()).collect())
}

/// The result of a function of the C library that returns -1 in case of an error.
fn check(result: impl Into<i64>) -> io::Result<usize> {
    usize::try_from(result.into()).map_err(|_| io::Error::last_os_error())
}

fn c_path(path: &Path) -> Result<CString> {
    let invalid = |_| CopyError::System(libc::EINVAL, vec![path.into()]);
    CString::new(path.as_os_str().as_bytes()).map_err(invalid)
}

/// Create a folder and those above it that are missing.
pub fn make_dirs(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty() && !p.exists()) {
        match make_dirs(parent) {
            // Somebody else has just created it.
            Err(CopyError::System(libc::EEXIST, _)) => {}
            result => result?,
        }
    }
    fs::create_dir(path).map_err(about(path))
}

fn make_link(target: &Path, link: &Path) -> Result<()> {
    std::os::unix::fs::symlink(target, link).map_err(|e| system(&e, &[target, link]))
}

/// Copy the contents of a file, replacing what is in `dst`.
fn copy_contents(src: &Path, dst: &Path) -> Result<()> {
    let from = fs::metadata(src);
    let to = fs::metadata(dst);
    if let (Ok(from), Ok(to)) = (&from, &to) {
        if (from.dev(), from.ino()) == (to.dev(), to.ino()) {
            return Err(CopyError::SameFile(src.into(), dst.into()));
        }
    }
    for (path, metadata) in [(src, &from), (dst, &to)] {
        // Opening one would wait for another program.
        if metadata.as_ref().is_ok_and(|m| m.file_type().is_fifo()) {
            return Err(CopyError::NamedPipe(path.into()));
        }
    }
    let mut source = File::open(src).map_err(about(src))?;
    let mut target = File::create(dst).map_err(about(dst))?;
    let both = |e: io::Error| system(&e, &[src, dst]);
    io::copy(&mut source, &mut target).map_err(both)?;
    // Some file systems only tell here that the data could not be written.
    // SAFETY: the descriptor is valid, and nobody else has it.
    check(unsafe { libc::close(target.into_raw_fd()) }).map_err(both)?;
    Ok(())
}

/// Copy extended attributes, as far as both file systems allow it.
fn copy_attributes(src: &Path, dst: &Path) -> Result<()> {
    let (c_src, c_dst) = (c_path(src)?, c_path(dst)?);
    let read = |f: &dyn Fn(*mut libc::c_void, usize) -> isize| -> io::Result<Vec<u8>> {
        loop {
            let size = check(f(std::ptr::null_mut(), 0) as i64)?;
            let mut buffer = vec![0u8; size];
            if size == 0 {
                return Ok(buffer);
            }
            match check(f(buffer.as_mut_ptr().cast(), size) as i64) {
                Ok(size) => {
                    buffer.truncate(size);
                    return Ok(buffer);
                }
                // It has grown meanwhile.
                Err(e) if e.raw_os_error() == Some(libc::ERANGE) => {}
                Err(e) => return Err(e),
            }
        }
    };
    let is_one_of =
        |error: &io::Error, codes: &[i32]| error.raw_os_error().is_some_and(|c| codes.contains(&c));

    // SAFETY: the strings are terminated, and `read` passes buffers with their size.
    let names = read(&|list, size| unsafe { libc::listxattr(c_src.as_ptr(), list.cast(), size) });
    let names = match names {
        Ok(names) => names,
        Err(e) if is_one_of(&e, &[libc::ENOTSUP, libc::ENODATA, libc::EINVAL]) => return Ok(()),
        Err(e) => return Err(system(&e, &[src])),
    };
    for name in names.split_inclusive(|&b| b == 0) {
        let Ok(name) = CStr::from_bytes_with_nul(name) else { continue };
        let ignored = [libc::EPERM, libc::ENOTSUP, libc::ENODATA, libc::EINVAL, libc::EACCES];
        // SAFETY: as above.
        let value = read(&|value, size| unsafe {
            libc::getxattr(c_src.as_ptr(), name.as_ptr(), value, size)
        });
        let result = value.map_err(|e| (e, src)).and_then(|value| {
            // SAFETY: as above.
            let result = unsafe {
                let data = value.as_ptr().cast();
                libc::setxattr(c_dst.as_ptr(), name.as_ptr(), data, value.len(), 0)
            };
            check(result).map_err(|e| (e, dst))
        });
        match result {
            Err((e, path)) if !is_one_of(&e, &ignored) => return Err(system(&e, &[path])),
            _ => {}
        }
    }
    Ok(())
}

/// Python's `shutil.copystat`: copy times, extended attributes and permissions.
fn copy_metadata(src: &Path, dst: &Path) -> Result<()> {
    let metadata = fs::metadata(src).map_err(about(src))?;
    let time = |sec, nsec| libc::timespec { tv_sec: sec, tv_nsec: nsec };
    let times = [
        time(metadata.atime(), metadata.atime_nsec()),
        time(metadata.mtime(), metadata.mtime_nsec()),
    ];
    let c_dst = c_path(dst)?;
    // SAFETY: the path is terminated and there are two times.
    let result = unsafe { libc::utimensat(libc::AT_FDCWD, c_dst.as_ptr(), times.as_ptr(), 0) };
    check(result).map_err(about(dst))?;
    // Before the file may become read-only
    copy_attributes(src, dst)?;
    let permissions = fs::Permissions::from_mode(metadata.mode() & 0o7777);
    fs::set_permissions(dst, permissions).map_err(about(dst))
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
    unless(copy_metadata(src, &dst), &[libc::EPERM, libc::ENOTSUP])
}

/// Whether `path` is somewhere in `folder`.
fn is_inside(path: &Path, folder: &Path) -> bool {
    let id = |p: &Path| fs::metadata(p).ok().map(|m| (m.dev(), m.ino()));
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
        return Err(CopyError::System(libc::EINVAL, vec![src.into(), dst.into()]));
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
    unless(fs::create_dir(dst).map_err(about(dst)), &[libc::EEXIST])?;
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
    unless(copy_metadata(src, dst), &[libc::EPERM])
}
