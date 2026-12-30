// SPDX-FileCopyrightText: 2002-2005 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2015 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later AND BSD-2-Clause
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/vc/mercurial.py` of Meld 3.24.1.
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

//! Mercurial

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use oxymeld_core::platform::from_bytes;

use crate::process::{self, argv};
use crate::{file_arg, ospath, split_records, Core, Plugin, Result, Runner, State, Vc, VcError};

#[derive(Clone)]
pub struct Mercurial(Core);

impl Mercurial {
    pub fn new(path: &Path) -> Result<Self> {
        Plugin::Mercurial.new_core(path).map(Mercurial)
    }
}

fn state_of(key: u8) -> Option<State> {
    Some(match key {
        b'?' => State::None,
        b'A' => State::New,
        b'C' => State::Normal,
        b'!' => State::Missing,
        b'I' => State::Ignored,
        b'M' => State::Modified,
        b'R' => State::Removed,
        _ => return None,
    })
}

impl Vc for Mercurial {
    fn plugin(&self) -> Plugin {
        Plugin::Mercurial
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
        runner(&argv!["hg", "commit", "-m", message], files, true, self.root());
        Ok(())
    }
    fn update(&self, runner: &Runner) -> Result<()> {
        runner(&argv!["hg", "pull", "-u"], &[], true, self.root());
        Ok(())
    }
    fn add(&self, runner: &Runner, files: &[PathBuf]) -> Result<()> {
        runner(&argv!["hg", "add"], files, true, self.root());
        Ok(())
    }
    fn remove(&self, runner: &Runner, files: &[PathBuf]) -> Result<()> {
        runner(&argv!["hg", "rm"], files, true, self.root());
        Ok(())
    }
    fn revert(&self, runner: &Runner, files: &[PathBuf]) -> Result<()> {
        runner(&argv!["hg", "revert"], files, true, self.root());
        Ok(())
    }

    fn get_path_for_repo_file(&self, path: &Path, commit: Option<&str>) -> Result<PathBuf> {
        if commit.is_some() {
            return Err(VcError::NotImplemented);
        }
        let path = self.0.repo_relative(self.plugin(), path)?;
        let suffix = ospath::extension(&path);
        let args = argv!["hg", "cat", file_arg(path)];
        Ok(process::call_temp_output(&args, self.root().as_os_str(), "", &suffix)?)
    }

    fn update_states(&mut self, path: &OsStr) -> Result<()> {
        let output = process::output(&argv!["hg", "status", "-A", path], Some(self.0.cwd()))?;
        // The source of a copy follows on a line that starts with two spaces.
        let records = split_records(&output, |line| {
            line.get(1) == Some(&b' ') && (line[0] == b' ' || state_of(line[0]).is_some())
        });
        self.0.forget(&self.0.absolute(path));
        for record in records {
            let [key, b' ', name @ ..] = &record[..] else {
                continue;
            };
            // Python bug: the source of a copy is taken for an unversioned file, unless its own
            // line happens to be processed later (the order is random).
            let Some(state) = state_of(*key) else {
                continue;
            };
            // Python bug: spaces at either end of a name are removed, and "../" is kept, so such
            // files are never found.
            let path = self.0.absolute(&from_bytes(name));
            self.0.set_state(path, state);
        }
        Ok(())
    }
}
