// SPDX-FileCopyrightText: 2010-2015 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2016 Guillaume Hoffmann <guillaumh@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later AND BSD-2-Clause
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/vc/darcs.py` of Meld 3.24.1.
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

//! Darcs

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use oxymeld_core::platform::from_bytes;

use crate::process::{self, argv};
use crate::{file_arg, ospath, split_records, Core, Plugin, Result, Runner, State, Vc, VcError};

#[derive(Clone)]
pub struct Darcs {
    core: Core,
    /// Old names of renamed files by new name
    old_names: HashMap<OsString, OsString>,
}

impl Darcs {
    pub fn new(path: &Path) -> Result<Self> {
        Ok(Darcs { core: Plugin::Darcs.new_core(path)?, old_names: HashMap::new() })
    }
}

/// Is version 2.10.3 or later installed?
///
/// Python bug: a tuple of strings is compared to a tuple of numbers. This raises an error, which
/// is taken for "not installed", so Darcs can never be used.
pub(crate) fn is_installed() -> bool {
    let Ok(output) = process::output(&argv!["darcs", "--version"], None) else {
        return false;
    };
    let text = String::from_utf8_lossy(&output);
    let version: Vec<u32> = text
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .split('.')
        .map_while(|part| part.parse().ok())
        .collect();
    version >= vec![2, 10, 3]
}

fn state_of(key: &[u8]) -> Option<State> {
    Some(match key {
        b"a" => State::None,
        b"A" => State::New,
        b"M" => State::Modified,
        b"M!" => State::Conflict,
        b"R" => State::Removed,
        b"F" => State::NonExist, // previous name of file
        b"T" => State::Renamed,  // new name of file
        _ => return None,
    })
}

/// Split "M ./name" into the key and the name
fn parse(record: &[u8]) -> Option<(&[u8], &[u8])> {
    let space = record.iter().position(|&c| c == b' ')?;
    let name = &record[space + 1..];
    name.starts_with(b"./").then_some((&record[..space], name))
}

impl Vc for Darcs {
    fn plugin(&self) -> Plugin {
        Plugin::Darcs
    }
    fn boxed_clone(&self) -> Box<dyn Vc> {
        Box::new(self.clone())
    }
    fn core(&self) -> &Core {
        &self.core
    }
    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    /// As in Python, the files are not used: everything is recorded.
    fn commit(&self, runner: &Runner, _files: &[PathBuf], message: &str) -> Result<()> {
        let command = argv!["darcs", "record", "-a", "-m", message];
        runner(&command, &[], true, self.root());
        Ok(())
    }
    fn update(&self, runner: &Runner) -> Result<()> {
        runner(&argv!["darcs", "pull", "-a"], &[], true, self.root());
        Ok(())
    }
    fn push(&self, runner: &Runner) -> Result<()> {
        runner(&argv!["darcs", "push", "-a"], &[], true, self.root());
        Ok(())
    }
    fn add(&self, runner: &Runner, files: &[PathBuf]) -> Result<()> {
        runner(&argv!["darcs", "add", "-r"], files, true, self.root());
        Ok(())
    }
    fn remove(&self, runner: &Runner, files: &[PathBuf]) -> Result<()> {
        runner(&argv!["darcs", "remove", "-r"], files, true, self.root());
        Ok(())
    }
    fn revert(&self, runner: &Runner, files: &[PathBuf]) -> Result<()> {
        runner(&argv!["darcs", "revert", "-a"], files, true, self.root());
        Ok(())
    }

    fn get_path_for_repo_file(&self, path: &Path, commit: Option<&str>) -> Result<PathBuf> {
        if commit.is_some() {
            return Err(VcError::NotImplemented);
        }
        let mut name = self.core.repo_relative(self.plugin(), path)?;
        // `darcs show contents` needs the path before the rename.
        if let Some(old) = self.old_names.get(path.as_os_str()) {
            name = self.core.repo_relative(self.plugin(), Path::new(old))?;
        }
        let suffix = ospath::extension(&name);
        let args = argv!["darcs", "show", "contents", file_arg(name)];
        Ok(process::call_temp_output(&args, self.root().as_os_str(), "", &suffix)?)
    }

    /// The path is not used, because darcs does not accept every path here.
    fn update_states(&mut self, _path: &OsStr) -> Result<()> {
        let args = argv!["darcs", "whatsnew", "-sl", "--machine-readable"];
        let output = process::output(&args, Some(self.core.cwd()))?;
        let records = split_records(&output, |line| {
            line.starts_with(b"No changes")
                || line.starts_with(b"What")
                || parse(line).is_some_and(|(key, _)| state_of(key).is_some())
        });

        // Everything is reported, so nothing that was known before is still needed.
        self.core.clear();
        self.old_names.clear();
        let mut old_name: Option<OsString> = None;
        for record in &records {
            let Some((key, name)) = parse(record) else {
                continue;
            };
            let state = state_of(key).unwrap_or(State::None);
            // Python bug: the names are relative to the root, but are taken as relative to the
            // location, so nothing is found if that is a sub-folder.
            let root = self.core.root.as_os_str();
            let path = ospath::normpath(&ospath::join(root, &from_bytes(name)));
            if state == State::NonExist {
                old_name = Some(path.clone());
            } else if state == State::Renamed {
                if let Some(old) = old_name.take() {
                    self.old_names.insert(path.clone(), old);
                }
            }
            // A file can be listed twice, e.g. as moved and then as modified; the last one counts.
            // Python bug: deleted files are not remembered, so they are missing in the view.
            self.core.set_state(path, state);
        }
        for (new, old) in &self.old_names {
            let relative = |path: &OsString| {
                self.core
                    .repo_relative(Plugin::Darcs, Path::new(path))
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            };
            let text = format!("{} ➡ {}", relative(old), relative(new));
            self.core.options.insert(new.clone(), text);
        }
        Ok(())
    }
}
