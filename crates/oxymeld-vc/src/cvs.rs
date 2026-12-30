// SPDX-FileCopyrightText: 2002-2005 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2015 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later AND BSD-2-Clause
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/vc/cvs.py` of Meld 3.24.1.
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

//! CVS

use std::collections::{HashMap, VecDeque};
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::process::{self, argv};
use crate::{file_arg, ospath, Core, Plugin, Result, Runner, State, Vc, VcError};

/// How many bytes of file names to give to one command; the system allows about 2 MB.
const MAX_ARGS: usize = 256 * 1024;

#[derive(Clone)]
pub struct Cvs(Core);

impl Cvs {
    pub fn new(path: &Path) -> Result<Self> {
        Plugin::Cvs.new_core(path).map(Cvs)
    }
}

/// CVSNT is a drop-in replacement for CVS; if found, it is used instead.
pub(crate) fn command() -> &'static str {
    static COMMAND: OnceLock<&str> = OnceLock::new();
    COMMAND.get_or_init(|| {
        use std::os::unix::fs::PermissionsExt;
        let path = std::env::var_os("PATH").unwrap_or_default();
        let found = std::env::split_paths(&path).any(|dir| {
            dir.join("cvsnt")
                .metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        });
        if found {
            "cvsnt"
        } else {
            "cvs"
        }
    })
}

fn state_of(status: &[u8]) -> State {
    match status {
        b"Locally Added" => State::New,
        b"Up-to-date" => State::Normal,
        b"!" => State::Missing,
        b"I" => State::Ignored,
        b"Locally Modified" => State::Modified,
        b"Locally Removed" => State::Removed,
        // "Unknown", and all that Meld does not know, e.g. "Needs Merge"
        _ => State::None,
    }
}

/// Split `File: name<spaces><tab>Status: status`
fn parse(line: &[u8]) -> Option<(&[u8], &[u8])> {
    const STATUS: &[u8] = b"Status:";
    let rest = line.strip_prefix(b"File:")?;
    let at = rest.windows(STATUS.len()).rposition(|w| w == STATUS)?;
    let name = rest[..at].trim_ascii();
    let name = name.strip_prefix(b"no file ").unwrap_or(name);
    Some((name, rest[at + STATUS.len()..].trim_ascii()))
}

/// All files in a folder, relative to `prefix`, grouped by folder
fn find_files(folder: &Path, prefix: &OsStr, found: &mut Vec<OsString>) {
    let mut folders = Vec::new();
    for item in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = item.file_name();
        let path = ospath::join(prefix, &name);
        // A link to a folder is neither a file nor followed.
        if item.file_type().is_ok_and(|t| t.is_dir()) {
            // Python bug: every folder whose name ends with "CVS" is left out.
            if name != "CVS" {
                folders.push((item.path(), path));
            }
        } else if !item.path().is_dir() {
            found.push(path);
        }
    }
    for (folder, prefix) in folders {
        find_files(&folder, &prefix, found);
    }
}

impl Vc for Cvs {
    fn plugin(&self) -> Plugin {
        Plugin::Cvs
    }
    fn boxed_clone(&self) -> Box<dyn Vc> {
        Box::new(self.clone())
    }
    fn core(&self) -> &Core {
        &self.0
    }
    fn core_mut(&mut self) -> &mut Core {
        &mut self.0
    }

    fn commit(&self, runner: &Runner, files: &[PathBuf], message: &str) -> Result<()> {
        let args = argv![command(), "commit", "-m", message];
        runner(&args, files, true, self.root());
        Ok(())
    }
    fn update(&self, runner: &Runner) -> Result<()> {
        runner(&argv![command(), "update"], &[], true, self.root());
        Ok(())
    }
    fn add(&self, runner: &Runner, files: &[PathBuf]) -> Result<()> {
        // CVS needs to add files together with all their parents, if those are unversioned yet.
        let root = self.root().as_os_str();
        let mut args: Vec<PathBuf> = Vec::new();
        for file in files.iter().filter(|f| f.is_file()) {
            let relative = ospath::relpath(file.as_os_str(), root);
            let bytes = relative.as_bytes();
            let ends = (0..=bytes.len()).filter(|&i| i == bytes.len() || bytes[i] == b'/');
            args.extend(ends.map(|i| ospath::join(root, OsStr::from_bytes(&bytes[..i])).into()));
        }
        runner(&argv![command(), "add"], &args, true, self.root());
        Ok(())
    }
    fn remove(&self, runner: &Runner, files: &[PathBuf]) -> Result<()> {
        runner(&argv![command(), "remove", "-f"], files, true, self.root());
        Ok(())
    }
    fn revert(&self, runner: &Runner, files: &[PathBuf]) -> Result<()> {
        runner(&argv![command(), "update", "-C"], files, true, self.root());
        Ok(())
    }

    fn get_path_for_repo_file(&self, path: &Path, commit: Option<&str>) -> Result<PathBuf> {
        if commit.is_some() {
            return Err(VcError::NotImplemented);
        }
        let path = self.0.repo_relative(self.plugin(), path)?;
        let suffix = ospath::extension(&path);
        let args = argv![command(), "-q", "update", "-p", file_arg(path)];
        let root = self.root().as_os_str();
        Ok(process::call_temp_output(&args, root, "", &suffix)?)
    }

    fn update_states(&mut self, path: &OsStr) -> Result<()> {
        let full = self.0.absolute(path);
        let files = if ospath::isdir(&full) {
            // Python bug: the names were relative to `path`, but used in the location.
            let mut prefix = ospath::relpath(&full, self.0.cwd());
            if prefix == "." {
                prefix.clear();
            }
            let mut files = Vec::new();
            find_files(Path::new(&full), &prefix, &mut files);
            files
        } else {
            vec![path.to_owned()]
        };
        self.0.forget(&full);

        // Python bug: with many files, the command line becomes too long and nothing works.
        let mut rest = &files[..];
        while !rest.is_empty() {
            let mut size = 0;
            let fitting = rest.iter().take_while(|f| {
                size += f.len() + 16;
                size <= MAX_ARGS
            });
            let (group, others) = rest.split_at(fitting.count().max(1));
            rest = others;

            let mut args = argv![command(), "-Q", "status"];
            args.extend(group.iter().cloned().map(file_arg));
            let output = process::output(&args, Some(self.0.cwd()))?;

            // The output has only the last part of each path, but is in the same order. CVS can
            // leave files out.
            // Python bug: then this is an error, or states are given to the wrong files.
            let mut by_name: HashMap<Vec<u8>, VecDeque<usize>> = HashMap::new();
            for (i, file) in group.iter().enumerate() {
                let name = ospath::basename(file);
                let name = name.as_bytes().trim_ascii().to_vec();
                by_name.entry(name).or_default().push_back(i);
            }
            let mut next = 0;
            for line in output.split(|&c| c == b'\n') {
                let Some((name, status)) = parse(line) else {
                    continue;
                };
                let Some(candidates) = by_name.get_mut(name) else {
                    continue;
                };
                while candidates.front().is_some_and(|&i| i < next) {
                    candidates.pop_front();
                }
                if let Some(i) = candidates.pop_front() {
                    next = i + 1;
                    let path = self.0.absolute(&group[i]);
                    self.0.set_state(path, state_of(status));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_lines() {
        assert_eq!(
            parse(b"File: a: b.txt         \tStatus: Up-to-date"),
            Some((&b"a: b.txt"[..], &b"Up-to-date"[..]))
        );
        assert_eq!(
            parse(b"File: no file b.txt\t\tStatus: Needs Checkout"),
            Some((&b"b.txt"[..], &b"Needs Checkout"[..]))
        );
        assert_eq!(parse(b"====="), None);
    }
}
