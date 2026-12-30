// SPDX-FileCopyrightText: The Meld authors
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/conf.py` of Meld 3.24.1.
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

//! Names and places; the counterpart of `meld/conf.py`.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const APPLICATION_NAME: &str = "Oxymeld";
pub const APPLICATION_ID: &str = "io.github.peniwize.Oxymeld";
pub const SETTINGS_SCHEMA_ID: &str = "io.github.peniwize.Oxymeld";
pub const RESOURCE_BASE: &str = "/io/github/peniwize/Oxymeld";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The version of Meld that this one is a port of
pub const MELD_VERSION: &str = "3.24.1";

struct Dirs {
    data: PathBuf,
    locale: PathBuf,
    uninstalled: bool,
}

fn dirs() -> &'static Dirs {
    static DIRS: OnceLock<Dirs> = OnceLock::new();
    DIRS.get_or_init(|| {
        // Relative to the program, so that it can be installed anywhere.
        let share = std::env::current_exe()
            .ok()
            .and_then(|exe| Some(exe.parent()?.parent()?.join("share")))
            .filter(|share| share.join("oxymeld/styles").is_dir());
        match share {
            Some(share) => Dirs {
                data: share.join("oxymeld"),
                locale: share.join("locale"),
                uninstalled: false,
            },
            None => Dirs {
                data: Path::new(env!("OUT_DIR")).join("share"),
                locale: Path::new(env!("OUT_DIR")).join("share/locale"),
                uninstalled: true,
            },
        }
    })
}

/// The directory with the style schemes.
pub fn data_dir() -> &'static Path {
    &dirs().data
}

pub fn locale_dir() -> &'static Path {
    &dirs().locale
}

/// Whether the program runs from its build directory.
pub fn is_uninstalled() -> bool {
    dirs().uninstalled
}

pub fn is_flatpak() -> bool {
    Path::new("/.flatpak-info").exists()
}
