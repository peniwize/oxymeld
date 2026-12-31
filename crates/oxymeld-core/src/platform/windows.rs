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

//! Windows.

use std::ffi::OsString;
use std::fs::{self, File, FileTimes, Metadata, OpenOptions};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::{AsRawHandle, IntoRawHandle};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus};
use windows_sys::Win32::Foundation as foundation;
use windows_sys::Win32::Storage::FileSystem as fsys;
use windows_sys::Win32::System::Console as console;
use windows_sys::Win32::System::StationsAndDesktops as stations;
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

/// Whether names of files follow the rules of Windows, with drives and `\`.
pub const WINDOWS_NAMES: bool = true;

/// The font of the editors, if the desktop has no setting for it: as in Meld
pub const MONOSPACE_FONT: &str = "Consolas 11";

/// Folders for temporary files, if the environment names none (as in Python's `tempfile`)
pub const TEMP_DIRS: &[&str] = &[r"c:\temp", r"c:\tmp", r"\temp", r"\tmp", "."];

/// The numbers of errors that are treated in a special way
pub mod error_codes {
    use super::foundation::*;
    pub const EXISTS: i32 = ERROR_ALREADY_EXISTS as i32;
    pub const INVALID: i32 = ERROR_INVALID_PARAMETER as i32;
    pub const INPUT_OUTPUT: i32 = ERROR_IO_DEVICE as i32;
    pub const NOT_FOUND: i32 = ERROR_FILE_NOT_FOUND as i32;
    pub const NOT_PERMITTED: i32 = ERROR_ACCESS_DENIED as i32;
    pub const NOT_SUPPORTED: i32 = ERROR_NOT_SUPPORTED as i32;
}

/// For functions of Windows, with a zero at the end
pub(super) fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

/// A name from bytes, for example from the output of a command.  Names are UTF-16 here, so what is
/// not valid UTF-8 cannot be the name of a file.
pub fn from_bytes(name: impl Into<Vec<u8>>) -> OsString {
    match String::from_utf8(name.into()) {
        Ok(name) => name.into(),
        Err(error) => String::from_utf8_lossy(error.as_bytes()).into_owned().into(),
    }
}

/// The message for the number of an error, in the language of the user.
pub fn error_text(code: i32) -> String {
    let text = io::Error::from_raw_os_error(code).to_string();
    text.rsplit_once(" (os error").map_or(text.as_str(), |(text, _)| text).to_owned()
}

/// Tells files apart, whatever their names are.
pub type FileId = (u64, u64);

/// `metadata` is that of `path`; for a link either its own or that of the file it points to.
pub fn file_id(path: &Path, metadata: &Metadata) -> io::Result<FileId> {
    let link = if metadata.is_symlink() { fsys::FILE_FLAG_OPEN_REPARSE_POINT } else { 0 };
    let file = OpenOptions::new()
        .access_mode(0)
        // The first one is needed to open a folder.
        .custom_flags(fsys::FILE_FLAG_BACKUP_SEMANTICS | link)
        .open(path)?;
    // SAFETY: the handle is valid, and the structure is only data.
    unsafe {
        let mut info: fsys::BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
        if fsys::GetFileInformationByHandle(file.as_raw_handle(), &mut info) == 0 {
            return Err(io::Error::last_os_error());
        }
        let index = u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow);
        Ok((info.dwVolumeSerialNumber.into(), index))
    }
}

/// Kind and permissions, as Python makes them up
pub fn mode(metadata: &Metadata) -> u32 {
    let kind = match metadata.is_dir() {
        true => super::S_IFDIR | 0o111,
        false => super::S_IFREG,
    };
    kind | if metadata.permissions().readonly() { 0o444 } else { 0o666 }
}

/// Times are counted in steps of 100 ns since 1601.
fn unix_time(time: u64) -> (i64, i64) {
    const STEPS: i64 = 10_000_000;
    let time = time as i64 - 11_644_473_600 * STEPS;
    (time.div_euclid(STEPS), time.rem_euclid(STEPS) * 100)
}

/// Seconds since 1970, and nanoseconds
pub fn modified(metadata: &Metadata) -> (i64, i64) {
    unix_time(metadata.last_write_time())
}

/// Changes whenever the file does, as far as Windows tells without opening it.
pub type Version = (u64, u64, u32);

pub fn version(metadata: &Metadata) -> Version {
    (metadata.creation_time(), metadata.last_write_time(), metadata.file_attributes())
}

/// Named pipes are not in folders here.
pub fn is_fifo(_metadata: &Metadata) -> bool {
    false
}

/// The name tells it here, not a permission.
pub fn is_executable(metadata: &Metadata) -> bool {
    metadata.is_file()
}

/// Create a file.  The folder for temporary files belongs to the user, and other users cannot read
/// what is in it.  Fails if there is something with this name.
pub fn create_private(path: &Path) -> io::Result<File> {
    OpenOptions::new().read(true).write(true).create_new(true).open(path)
}

/// Delete a file, also one that nobody may change.
pub fn remove_file(path: &Path) -> io::Result<()> {
    let mut permissions = fs::metadata(path)?.permissions();
    if permissions.readonly() {
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(path, permissions)?;
    }
    fs::remove_file(path)
}

/// Let nobody change the file.
pub fn set_read_only(path: &Path) -> io::Result<()> {
    let mut permissions = fs::metadata(path)?.permissions();
    permissions.set_readonly(true);
    fs::set_permissions(path, permissions)
}

pub fn make_link(target: &Path, link: &Path) -> io::Result<()> {
    // The kinds are different; a relative target starts at the folder of the link.
    let full = link.parent().unwrap_or(Path::new("")).join(target);
    if full.is_dir() {
        std::os::windows::fs::symlink_dir(target, link)
    } else {
        std::os::windows::fs::symlink_file(target, link)
    }
}

/// Some file systems only tell here that the data could not be written.
pub fn close(file: File) -> io::Result<()> {
    // SAFETY: the handle is valid, and nobody else has it.
    match unsafe { foundation::CloseHandle(file.into_raw_handle()) } {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}

/// Whether the file system is kept in memory; GLib does not watch files there.
pub fn is_in_memory(_path: &Path) -> bool {
    false
}

/// An error, and the file that it is about
type FileError = (io::Error, PathBuf);

/// Python's `shutil.copystat`: copy times, and whether the file is read-only.
pub fn copy_metadata(src: &Path, dst: &Path) -> Result<(), FileError> {
    let metadata = fs::metadata(src).map_err(|e| (e, src.to_owned()))?;
    let copy = || {
        let times = FileTimes::new().set_accessed(metadata.accessed()?);
        let times = times.set_modified(metadata.modified()?);
        OpenOptions::new()
            .access_mode(fsys::FILE_WRITE_ATTRIBUTES)
            .custom_flags(fsys::FILE_FLAG_BACKUP_SEMANTICS)
            .open(dst)?
            .set_times(times)?;
        let mut permissions = fs::metadata(dst)?.permissions();
        permissions.set_readonly(metadata.permissions().readonly());
        fs::set_permissions(dst, permissions)
    };
    copy().map_err(|e| (e, dst.to_owned()))
}

/// End a program.  It cannot be asked to do so here if it has no window.
pub fn terminate(child: &mut Child) {
    let _ = child.kill();
}

/// Python's `Popen.returncode`
pub fn exit_number(status: ExitStatus) -> i32 {
    status.code().unwrap_or(0)
}

/// Without this, a window opens for each command.
pub fn hide_console(command: &mut Command) -> &mut Command {
    command.creation_flags(CREATE_NO_WINDOW)
}

/// Whether windows can be shown: not in a service, such as a session of SSH.
///
/// GTK crashes there, instead of reporting an error.
pub fn has_display() -> bool {
    const VISIBLE: u32 = 1;
    // SAFETY: a structure of numbers, and its size
    unsafe {
        let mut flags: stations::USEROBJECTFLAGS = std::mem::zeroed();
        let found = stations::GetUserObjectInformationW(
            stations::GetProcessWindowStation(),
            stations::UOI_FLAGS,
            (&raw mut flags).cast(),
            size_of::<stations::USEROBJECTFLAGS>() as u32,
            std::ptr::null_mut(),
        );
        found == 0 || flags.dwFlags & VISIBLE != 0
    }
}

/// Show what the program prints in the console that it was started from, if any.
///
/// A program with windows is not connected to it, so that none opens when it is started in
/// another way.  Output to a file or another program needs nothing.
pub fn attach_console() {
    extern "C" {
        fn __acrt_iob_func(number: u32) -> *mut libc::FILE;
    }
    let streams = [(console::STD_OUTPUT_HANDLE, 1), (console::STD_ERROR_HANDLE, 2)];
    // SAFETY: called before other threads start; the texts end with a zero.
    unsafe {
        let is_missing = |id| {
            let handle = console::GetStdHandle(id);
            handle.is_null() || handle == foundation::INVALID_HANDLE_VALUE
        };
        let missing = streams.map(|(id, number)| is_missing(id).then_some((id, number)));
        if missing == [None, None] || console::AttachConsole(console::ATTACH_PARENT_PROCESS) == 0 {
            return;
        }
        for (id, number) in missing.into_iter().flatten() {
            if let Ok(file) = OpenOptions::new().read(true).write(true).open("CONOUT$") {
                console::SetStdHandle(id, file.into_raw_handle());
            }
            // GLib prints with the functions of C.
            libc::freopen(c"CONOUT$".as_ptr(), c"w".as_ptr(), __acrt_iob_func(number));
        }
    }
}
