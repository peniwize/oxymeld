// SPDX-FileCopyrightText: 2002-2005 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2012-2015 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later AND BSD-2-Clause
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/vc/_null.py` of Meld 3.24.1.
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

//! The back end for folders without version control

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::{ospath, process, Core, Plugin, Result, Vc};

#[derive(Clone)]
pub struct Null(Core);

impl Null {
    pub fn new(path: &Path) -> Result<Self> {
        Plugin::Null.new_core(path).map(Null)
    }
}

impl Vc for Null {
    fn plugin(&self) -> Plugin {
        Plugin::Null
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
    fn update_states(&mut self, _path: &OsStr) -> Result<()> {
        Ok(())
    }

    fn get_path_for_repo_file(&self, path: &Path, _commit: Option<&str>) -> Result<PathBuf> {
        let suffix = ospath::extension(path.as_os_str());
        Ok(process::copy_to_temp(path, &suffix)?)
    }
}
