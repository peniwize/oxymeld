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

//! Linux, macOS and other systems like Unix.

use std::ffi::{c_void, CStr, CString, OsString};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io;
use std::os::fd::IntoRawFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus};

/// Whether names of files follow the rules of Windows, with drives and `\`.
pub const WINDOWS_NAMES: bool = false;

/// The font of the editors, if the desktop has no setting for it
pub const MONOSPACE_FONT: &str = "monospace";

/// Folders for temporary files, if the environment names none (as in Python's `tempfile`)
pub const TEMP_DIRS: &[&str] = &["/tmp", "/var/tmp", "/usr/tmp", "."];

/// The numbers of errors that are treated in a special way
pub mod error_codes {
    pub const EXISTS: i32 = libc::EEXIST;
    pub const INVALID: i32 = libc::EINVAL;
    pub const INPUT_OUTPUT: i32 = libc::EIO;
    pub const NOT_FOUND: i32 = libc::ENOENT;
    pub const NOT_PERMITTED: i32 = libc::EPERM;
    pub const NOT_SUPPORTED: i32 = libc::ENOTSUP;
}

/// A name from bytes, for example from the output of a command
pub fn from_bytes(name: impl Into<Vec<u8>>) -> OsString {
    OsString::from_vec(name.into())
}

/// The message for the number of an error, in the language of the user.
pub fn error_text(code: i32) -> String {
    let mut buffer = [0; 256];
    // SAFETY: the buffer is valid, and always terminated by strerror_r.
    unsafe {
        libc::strerror_r(code, buffer.as_mut_ptr(), buffer.len());
        CStr::from_ptr(buffer.as_ptr()).to_string_lossy().into_owned()
    }
}

/// Tells files apart, whatever their names are.
pub type FileId = (u64, u64);

/// `metadata` is that of `path`; for a link either its own or that of the file it points to.
pub fn file_id(_path: &Path, metadata: &Metadata) -> io::Result<FileId> {
    Ok((metadata.dev(), metadata.ino()))
}

/// Kind and permissions
pub fn mode(metadata: &Metadata) -> u32 {
    metadata.mode()
}

/// Seconds since 1970, and nanoseconds
pub fn modified(metadata: &Metadata) -> (i64, i64) {
    (metadata.mtime(), metadata.mtime_nsec())
}

/// Changes whenever the file does.
pub type Version = (FileId, i64, i64, i64);

pub fn version(metadata: &Metadata) -> Version {
    let id = (metadata.dev(), metadata.ino());
    (id, metadata.mtime_nsec(), metadata.ctime(), metadata.ctime_nsec())
}

/// Opening a named pipe waits for another program.
pub fn is_fifo(metadata: &Metadata) -> bool {
    metadata.file_type().is_fifo()
}

pub fn is_executable(metadata: &Metadata) -> bool {
    metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
}

/// Create a file that only the user can read.  Fails if there is something with this name, also a
/// link to nowhere.
pub fn create_private(path: &Path) -> io::Result<File> {
    OpenOptions::new().read(true).write(true).create_new(true).mode(0o600).open(path)
}

/// Delete a file, also one that nobody may change.
pub fn remove_file(path: &Path) -> io::Result<()> {
    fs::remove_file(path)
}

/// Let nobody change the file.
pub fn set_read_only(path: &Path) -> io::Result<()> {
    fs::set_permissions(path, fs::Permissions::from_mode(0o444))
}

pub fn make_link(target: &Path, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

/// The result of a function of the C library that returns -1 in case of an error.
fn check(result: impl Into<i64>) -> io::Result<usize> {
    usize::try_from(result.into()).map_err(|_| io::Error::last_os_error())
}

/// Some file systems only tell here that the data could not be written.
pub fn close(file: File) -> io::Result<()> {
    // SAFETY: the descriptor is valid, and nobody else has it.
    check(unsafe { libc::close(file.into_raw_fd()) }).map(|_| ())
}

/// Whether the file system is kept in memory; GLib does not watch files there.
pub fn is_in_memory(path: &Path) -> bool {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        // For a file that does not exist yet, its folder counts.
        let existing = path.ancestors().find(|p| p.exists());
        let Some(Ok(path)) = existing.map(c_path) else { return false };
        // SAFETY: the structure is only data, and the path is terminated.
        unsafe {
            let mut info: libc::statfs = std::mem::zeroed();
            libc::statfs(path.as_ptr(), &mut info) == 0
                && i128::from(info.f_type) == i128::from(libc::TMPFS_MAGIC)
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    {
        let _ = path;
        false
    }
}

fn c_path(path: &Path) -> io::Result<CString> {
    CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))
}

/// An error, and the file that it is about
type FileError = (io::Error, PathBuf);

/// Python's `shutil.copystat`: copy times, extended attributes and permissions.
pub fn copy_metadata(src: &Path, dst: &Path) -> Result<(), FileError> {
    let about_src = |e| (e, src.to_owned());
    let about_dst = |e| (e, dst.to_owned());
    let metadata = fs::metadata(src).map_err(about_src)?;
    let time = |sec, nsec| libc::timespec { tv_sec: sec, tv_nsec: nsec };
    let times = [
        time(metadata.atime(), metadata.atime_nsec()),
        time(metadata.mtime(), metadata.mtime_nsec()),
    ];
    let c_dst = c_path(dst).map_err(about_dst)?;
    // SAFETY: the path is terminated and there are two times.
    let result = unsafe { libc::utimensat(libc::AT_FDCWD, c_dst.as_ptr(), times.as_ptr(), 0) };
    check(result).map_err(about_dst)?;
    // Before the file may become read-only
    copy_attributes(src, dst)?;
    let permissions = fs::Permissions::from_mode(metadata.mode() & 0o7777);
    fs::set_permissions(dst, permissions).map_err(about_dst)
}

/// The functions for extended attributes have two more parameters on macOS, and others elsewhere.
mod attributes {
    use super::*;
    use std::ffi::c_char;

    #[cfg(target_os = "macos")]
    pub unsafe fn list(path: *const c_char, list: *mut c_char, size: usize) -> isize {
        libc::listxattr(path, list, size, 0)
    }
    #[cfg(target_os = "macos")]
    pub unsafe fn get(
        path: *const c_char,
        name: *const c_char,
        value: *mut c_void,
        size: usize,
    ) -> isize {
        libc::getxattr(path, name, value, size, 0, 0)
    }
    #[cfg(target_os = "macos")]
    pub unsafe fn set(
        path: *const c_char,
        name: *const c_char,
        value: *const c_void,
        size: usize,
    ) -> i32 {
        libc::setxattr(path, name, value, size, 0, 0)
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub unsafe fn list(path: *const c_char, list: *mut c_char, size: usize) -> isize {
        libc::listxattr(path, list, size)
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub unsafe fn get(
        path: *const c_char,
        name: *const c_char,
        value: *mut c_void,
        size: usize,
    ) -> isize {
        libc::getxattr(path, name, value, size)
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub unsafe fn set(
        path: *const c_char,
        name: *const c_char,
        value: *const c_void,
        size: usize,
    ) -> i32 {
        libc::setxattr(path, name, value, size, 0)
    }

    /// Python copies them only on Linux.
    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
    pub unsafe fn list(_: *const c_char, _: *mut c_char, _: usize) -> isize {
        0
    }
    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
    pub unsafe fn get(_: *const c_char, _: *const c_char, _: *mut c_void, _: usize) -> isize {
        0
    }
    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
    pub unsafe fn set(_: *const c_char, _: *const c_char, _: *const c_void, _: usize) -> i32 {
        0
    }
}

/// Copy extended attributes, as far as both file systems allow it.
fn copy_attributes(src: &Path, dst: &Path) -> Result<(), FileError> {
    let about_src = |e| (e, src.to_owned());
    let c_src = c_path(src).map_err(about_src)?;
    let c_dst = c_path(dst).map_err(|e| (e, dst.to_owned()))?;
    let read = |f: &dyn Fn(*mut c_void, usize) -> isize| -> io::Result<Vec<u8>> {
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
    let names = read(&|list, size| unsafe { attributes::list(c_src.as_ptr(), list.cast(), size) });
    let names = match names {
        Ok(names) => names,
        Err(e) if is_one_of(&e, &[libc::ENOTSUP, libc::ENODATA, libc::EINVAL]) => return Ok(()),
        Err(e) => return Err(about_src(e)),
    };
    for name in names.split_inclusive(|&b| b == 0) {
        let Ok(name) = CStr::from_bytes_with_nul(name) else { continue };
        let ignored = [libc::EPERM, libc::ENOTSUP, libc::ENODATA, libc::EINVAL, libc::EACCES];
        // SAFETY: as above.
        let value = read(&|value, size| unsafe {
            attributes::get(c_src.as_ptr(), name.as_ptr(), value, size)
        });
        let result = value.map_err(|e| (e, src)).and_then(|value| {
            // SAFETY: as above.
            let result = unsafe {
                let data = value.as_ptr().cast();
                attributes::set(c_dst.as_ptr(), name.as_ptr(), data, value.len())
            };
            check(result).map_err(|e| (e, dst))
        });
        match result {
            Err((e, path)) if !is_one_of(&e, &ignored) => return Err((e, path.to_owned())),
            _ => {}
        }
    }
    Ok(())
}

/// Ask a program to end, which lets it clean up: git then removes its lock file.
///
/// Only for a child that has not been waited for; after that, its number may belong to another one.
pub fn terminate(child: &mut Child) {
    if let Ok(pid) = libc::pid_t::try_from(child.id()) {
        // SAFETY: plain system call.
        unsafe { libc::kill(pid, libc::SIGTERM) };
    }
}

/// Python's `Popen.returncode`: a negative number if a signal has ended it
pub fn exit_number(status: ExitStatus) -> i32 {
    status.code().unwrap_or_else(|| -status.signal().unwrap_or(0))
}

/// Commands open no window here.
pub fn hide_console(command: &mut Command) -> &mut Command {
    command
}

/// Whether windows can be shown: GTK finds out itself.
pub fn has_display() -> bool {
    true
}

/// Show what the program prints; there is nothing to do here.
pub fn attach_console() {}
